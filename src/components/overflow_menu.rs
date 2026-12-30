use crate::annotations::{
    generate_default_label, now_iso8601, Annotation, AnnotationId, AnnotationKind, AnnotationSet,
    Marker, Region,
};
use crate::canvas::spectrogram_renderer::freq_to_y;
use crate::components::channel_delay_row::{ChannelDelayRow, DelayRegion};
use crate::components::file_sidebar::export_section::open_export_panel;
use crate::components::file_sidebar::settings_panel::{delete_annotation, toggle_annotation_lock};
use crate::components::icons::Icon;
use crate::components::item_play::{
    play_button_width, selected_annotations_play, ItemPlayButton, ItemZoomButton, PlaySettingRow,
    BTN_GAP, BTN_SIZE,
};
use crate::components::off_button::OffButton;
use crate::components::surface_3d::open_surface_3d;
use crate::off::Off;
use crate::state::store_fields::*;
use crate::state::{ActiveFocus, AppState, Selection};
use leptos::prelude::*;

// Icons for the expand/contract freq buttons.
// Expand = "remove frequency bounds" (treat as full range).
// Contract = "snap frequency to current view/focus".
const ICON_EXPAND: Icon = Icon::Fullscreen;
const ICON_CONTRACT: Icon = Icon::Window;

/// Creates an annotation from the current transient selection and enters label-edit mode.
pub fn annotate_selection(state: &AppState) {
    let selection = state.interaction.selection().get_untracked();
    let file_idx = state.library.current_index().get_untracked();
    if let (Some(sel), Some(idx)) = (selection, file_idx) {
        let has_freq = sel.freq_low.is_some() && sel.freq_high.is_some();
        let Some(file_id) = state.file_id_at(idx) else {
            return;
        };
        let new_set = state.library.files().with_untracked(|files| {
            files.get(idx).map(|f| {
                let id = f.identity.clone().unwrap_or_else(|| {
                    crate::file_identity::identity_layer1(
                        &f.name,
                        f.audio.metadata.file_size,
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
        let Some(new_set) = new_set else {
            return;
        };
        state.snapshot_annotations();
        let ann_id = AnnotationId::new();
        state.annotations.store().update(|store| {
            let set = store.entry_or_insert_with(file_id, || new_set);
            {
                let mut kind = AnnotationKind::Region(Region {
                    time_start: sel.time_start,
                    time_end: sel.time_end,
                    freq_low: sel.freq_low,
                    freq_high: sel.freq_high,
                    label: None,
                    color: None,
                    locked: None,
                });
                let default_label = generate_default_label(&set.annotations, &kind, None);
                if let AnnotationKind::Region(ref mut r) = kind {
                    r.label = Some(default_label);
                }
                set.annotations.push(Annotation {
                    id: ann_id.clone(),
                    kind,
                    created_at: now_iso8601(),
                    modified_at: now_iso8601(),
                    notes: None,
                    parent_id: None,
                    sort_order: None,
                    tags: Vec::new(),
                    label_default: Some(true),
                    play: None,
                    unknown: Default::default(),
                });
            }
        });
        state.annotations.dirty().set(true);
        state.annotations.visible().set(true);
        state.interaction.selection().set(None);
        state.annotations.selected_ids().set(vec![ann_id]);
        state
            .interaction
            .active_focus()
            .set(Some(ActiveFocus::Annotations));
        // Auto-enter label editing for the new annotation (floating editor)
        state.annotations.editing().set(true);
        state.annotations.is_new_edit().set(true);
        state.show_info_toast(if has_freq {
            "Region annotated"
        } else {
            "Segment annotated"
        });
    }
}

/// Drop an annotation marker at the given time on the current file, open label
/// edit. Called from the keyboard shortcut (Shift+M) and the overflow menu.
pub fn add_marker_at_time(state: &AppState, time: f64) {
    let ids = insert_markers(state, &[time]);
    if ids.is_empty() {
        return;
    }
    state.annotations.selected_ids().set(ids);
    state
        .interaction
        .active_focus()
        .set(Some(ActiveFocus::Annotations));
    state.annotations.editing().set(true);
    state.annotations.is_new_edit().set(true);
    state.show_info_toast("Marker added");
}

/// Adds a marker annotation at each of `times` to the open file, as one step for Undo.
/// Gives their ids: none without an open file.
pub fn insert_markers(state: &AppState, times: &[f64]) -> Vec<AnnotationId> {
    let Some(idx) = state.library.current_index().get_untracked() else {
        return Vec::new();
    };
    let duration = state
        .library
        .files()
        .with_untracked(|files| files.get(idx).map(|f| f.audio.duration_secs).unwrap_or(0.0));
    let Some(file_id) = state.file_id_at(idx) else {
        return Vec::new();
    };
    if duration <= 0.0 || times.is_empty() {
        return Vec::new();
    }
    let new_set = state.library.files().with_untracked(|files| {
        files.get(idx).map(|f| {
            let id = f.identity.clone().unwrap_or_else(|| {
                crate::file_identity::identity_layer1(&f.name, f.audio.metadata.file_size)
            });
            AnnotationSet::new_with_metadata(id, &f.audio, f.cached_peak_db, f.cached_full_peak_db)
        })
    });
    let Some(new_set) = new_set else {
        return Vec::new();
    };
    state.snapshot_annotations();
    let mut ids = Vec::new();
    state.annotations.store().update(|store| {
        let set = store.entry_or_insert_with(file_id, || new_set);
        for time in times {
            let mut kind = AnnotationKind::Marker(Marker {
                time: time.clamp(0.0, duration),
                label: None,
                color: None,
            });
            let default_label = generate_default_label(&set.annotations, &kind, None);
            if let AnnotationKind::Marker(ref mut m) = kind {
                m.label = Some(default_label);
            }
            let id = AnnotationId::new();
            ids.push(id.clone());
            set.annotations.push(Annotation {
                id,
                kind,
                created_at: now_iso8601(),
                modified_at: now_iso8601(),
                notes: None,
                parent_id: None,
                sort_order: None,
                tags: Vec::new(),
                label_default: Some(true),
                play: None,
                unknown: Default::default(),
            });
        }
    });
    state.annotations.dirty().set(true);
    state.annotations.visible().set(true);
    ids
}

/// Get frequency bounds from focus stack or display range.
fn get_freq_bounds(state: &AppState) -> (f64, f64) {
    let ff = state
        .viewmode
        .focus_stack()
        .get_untracked()
        .effective_range_ignoring_hfr();
    if ff.is_active() {
        (ff.lo, ff.hi)
    } else {
        let files = state.library.files().get_untracked();
        let idx = state.library.current_index().get_untracked().unwrap_or(0);
        let file_max = files
            .get(idx)
            .map(|f| f.spectrogram.max_freq)
            .unwrap_or(96_000.0);
        (
            state.view.min_display_freq().get_untracked().unwrap_or(0.0),
            state
                .view
                .max_display_freq()
                .get_untracked()
                .unwrap_or(file_max),
        )
    }
}

/// Format freq range for tooltip.
fn fmt_freq_range(lo: f64, hi: f64) -> String {
    format!("{:.0}\u{2013}{:.0} kHz", lo / 1000.0, hi / 1000.0)
}

/// Where the main view's chart canvas sits inside `.main-overlays`, in CSS pixels.
#[derive(Clone, Copy)]
pub(crate) struct ChartCanvasBox {
    pub left: f64,
    pub top: f64,
    pub height: f64,
    /// Canvas top edge, relative to the browser window.
    pub viewport_top: f64,
}

/// Measures the chart canvas. `.main-overlays` covers the whole main view,
/// including the frequency gutter, so an overlay placed from canvas coordinates
/// has to add `left` and `top`. Measured because the gutter's width depends on
/// the view and on mobile layout.
pub(crate) fn chart_canvas_box() -> ChartCanvasBox {
    let doc = web_sys::window().and_then(|w| w.document());
    let rect_of = |selector: &str| {
        doc.as_ref()?
            .query_selector(selector)
            .ok()
            .flatten()
            .map(|el| el.get_bounding_client_rect())
    };
    match (
        rect_of(".main-view .chart-stage > canvas"),
        rect_of(".main-overlays"),
    ) {
        (Some(canvas), Some(overlays)) => ChartCanvasBox {
            left: canvas.left() - overlays.left(),
            top: canvas.top() - overlays.top(),
            height: canvas.height(),
            viewport_top: canvas.top(),
        },
        _ => ChartCanvasBox {
            left: 0.0,
            top: 0.0,
            height: 400.0,
            viewport_top: 0.0,
        },
    }
}

/// Shared: pixel position of the TOP-LEFT corner of a
/// `[time_start, time_end] × freq_high` box, relative to the spectrogram canvas, on the 3D
/// picture when there is a `floor`.
/// Returns `None` when the box is entirely off-screen (so a valid box sitting in
/// the top-left corner — x≈0, y≈0 — is not mistaken for "no selection").
fn corner_top_left(
    time_start: f64,
    time_end: f64,
    freq_high: Option<f64>,
    scroll_offset: f64,
    time_resolution: f64,
    zoom: f64,
    canvas_width: f64,
    canvas_height: f64,
    min_freq: f64,
    max_freq: f64,
    floor: Option<&crate::view_3d::Floor>,
) -> Option<(f64, f64)> {
    let visible_time = (canvas_width / zoom) * time_resolution;
    if visible_time <= 0.0 {
        return None;
    }
    let px_per_sec = canvas_width / visible_time;
    let x0 = (time_start - scroll_offset) * px_per_sec;
    let x1 = (time_end - scroll_offset) * px_per_sec;
    let y = match freq_high {
        Some(fh) => freq_to_y(fh, min_freq, max_freq, canvas_height).max(0.0),
        None => 0.0,
    };
    let (left, right) = crate::view_3d::seen_on(floor, canvas_width, y);
    // Entirely off-screen: right edge left of the
    // visible area, or left edge past the right.
    if x1 <= left || x0 >= right {
        return None;
    }
    let x = x0.clamp(left, right);
    Some(floor.map_or((x, y), |f| f.project(x, y)))
}

/// A position on the flat spectrogram, moved to where it is on the 3D one
/// while the main view is in 3D. Tracked.
pub(crate) fn on_picture(
    state: AppState,
    (x, y): (f64, f64),
    width: f64,
    height: f64,
) -> (f64, f64) {
    crate::view_3d::floor(state, width, height).map_or((x, y), |f| f.project(x, y))
}

/// Top-left corner of the transient selection.
fn selection_top_left(
    sel: &Selection,
    scroll_offset: f64,
    time_resolution: f64,
    zoom: f64,
    canvas_width: f64,
    canvas_height: f64,
    min_freq: f64,
    max_freq: f64,
    floor: Option<&crate::view_3d::Floor>,
) -> Option<(f64, f64)> {
    corner_top_left(
        sel.time_start,
        sel.time_end,
        sel.freq_high,
        scroll_offset,
        time_resolution,
        zoom,
        canvas_width,
        canvas_height,
        min_freq,
        max_freq,
        floor,
    )
}

/// Top-left corner of an annotation region.
fn annotation_top_left(
    time_start: f64,
    time_end: f64,
    freq_high: Option<f64>,
    scroll_offset: f64,
    time_resolution: f64,
    zoom: f64,
    canvas_width: f64,
    canvas_height: f64,
    min_freq: f64,
    max_freq: f64,
    floor: Option<&crate::view_3d::Floor>,
) -> Option<(f64, f64)> {
    corner_top_left(
        time_start,
        time_end,
        freq_high,
        scroll_offset,
        time_resolution,
        zoom,
        canvas_width,
        canvas_height,
        min_freq,
        max_freq,
        floor,
    )
}

/// Renders the "..." overflow menus for the transient selection and annotations.
/// Mounted inside `main-overlays` in app.rs.
#[component]
pub fn CanvasOverflowMenus() -> impl IntoView {
    let state = expect_context::<AppState>();

    view! {
        {move || {
            let focus = state.interaction.active_focus().get();
            if focus != Some(ActiveFocus::TransientSelection) {
                state.interaction.selection_overflow_open().set(false);
            }
            if focus != Some(ActiveFocus::Annotations) {
                state.interaction.annotation_overflow_open().set(false);
            }
            match focus {
                Some(ActiveFocus::TransientSelection) => {
                    if state.interaction.selection().get().is_some() {
                        Some(view! { <SelectionOverflowMenu /> }.into_any())
                    } else {
                        None
                    }
                }
                Some(ActiveFocus::Annotations) => {
                    let ids = state.annotations.selected_ids().get();
                    if !ids.is_empty() {
                        Some(view! { <AnnotationOverflowMenu /> }.into_any())
                    } else {
                        None
                    }
                }
                _ => None,
            }
        }}
    }
}

const BTN_MARGIN: f64 = 4.0;

/// Menus this close to the canvas's right edge open leftward. Wider than the
/// menus' usual width, so they don't run off the screen.
const MENU_FLIP_DISTANCE: f64 = 220.0;

/// Menus with less room than this below the "..." button open upward. Calls often
/// sit low on the chart, where a downward menu would run off the bottom of the
/// window and hide its action buttons. Taller than the tallest menu, which is the
/// annotation menu at about 330 px.
const MENU_FLIP_UP_DISTANCE: f64 = 360.0;

/// Inline style and class for the "..." anchor at the top-left corner of a
/// selection or annotation. `x` and `y` are canvas coordinates. The buttons
/// ("..." and the play button, `play_w` wide) stay on the canvas when the
/// corner is near its right edge.
fn overflow_anchor(x: f64, y: f64, canvas_w: f64, play_w: f64) -> (String, &'static str) {
    let chart = chart_canvas_box();
    // "...", play and Zoom.
    let buttons_w = BTN_SIZE + BTN_GAP + play_w + BTN_GAP + BTN_SIZE;
    let left = (x + BTN_MARGIN)
        .min((canvas_w - buttons_w - BTN_MARGIN).max(0.0))
        .max(0.0);
    let top = (y + BTN_MARGIN).max(0.0);
    let window_height = web_sys::window()
        .and_then(|w| w.inner_height().ok())
        .and_then(|h| h.as_f64())
        .unwrap_or(f64::MAX);
    let room_below = window_height - (chart.viewport_top + top + BTN_SIZE);
    let opens_left = canvas_w - left < MENU_FLIP_DISTANCE;
    let opens_up = room_below < MENU_FLIP_UP_DISTANCE;
    let class = match (opens_left, opens_up) {
        (false, false) => "canvas-overflow-anchor",
        (true, false) => "canvas-overflow-anchor menu-opens-left",
        (false, true) => "canvas-overflow-anchor menu-opens-up",
        (true, true) => "canvas-overflow-anchor menu-opens-left menu-opens-up",
    };
    let style = format!(
        "position: absolute; left: {:.0}px; top: {:.0}px; pointer-events: auto; z-index: 25;",
        left + chart.left,
        top + chart.top,
    );
    (style, class)
}

/// Frequency row: "Freq: 20–50 kHz" on the left, [⇅] [⇵] buttons on the right.
/// Buttons are always shown; disabled when they wouldn't change anything.
#[component]
fn FreqRow(
    /// Displayed freq range (or em-dash).
    #[prop(into)]
    freq_text: Signal<String>,
    /// Whether the target currently has a freq range.
    #[prop(into)]
    has_freq: Signal<bool>,
    /// Whether the current freq range already matches the snap-to-view target.
    #[prop(into)]
    matches_view: Signal<bool>,
    /// Tooltip extension for the contract button (e.g. "Snap to 20–50 kHz").
    #[prop(into)]
    contract_target: Signal<String>,
    /// Remove freq bounds (expand to full).
    on_expand: Callback<()>,
    /// Snap freq to current view/focus.
    on_contract: Callback<()>,
) -> impl IntoView {
    let state = expect_context::<AppState>();
    let expand_off = Signal::derive(move || (!has_freq.get()).then_some(Off::FullRange));
    let contract_off = Signal::derive(move || {
        matches_view.get().then(|| {
            let (lo, hi) = get_freq_bounds(&state);
            Off::AtBand(lo, hi)
        })
    });

    view! {
        <div class="canvas-overflow-freq-row">
            <span class="canvas-overflow-freq-text">{"Freq: "}{move || freq_text.get()}</span>
            <div class="canvas-overflow-btn-group">
                <OffButton
                    class="canvas-overflow-action-btn"
                    off=expand_off
                    title="Full frequency range (remove bounds)"
                    on_press=Callback::new(move |_| on_expand.run(()))
                >
                    <Icon kind=ICON_EXPAND />
                </OffButton>
                <OffButton
                    class="canvas-overflow-action-btn"
                    off=contract_off
                    title=Signal::derive(move || {
                        let t = contract_target.get();
                        if t.is_empty() {
                            "Snap to band".to_string()
                        } else {
                            format!("Snap to band ({})", t)
                        }
                    })
                    on_press=Callback::new(move |_| on_contract.run(()))
                >
                    <Icon kind=ICON_CONTRACT />
                </OffButton>
            </div>
        </div>
    }
}

/// "..." overflow button + dropdown for transient selection.
#[component]
fn SelectionOverflowMenu() -> impl IntoView {
    let state = expect_context::<AppState>();
    let is_open = state.interaction.selection_overflow_open();

    // Reactive position: top-left corner of selection, in canvas coordinates
    let pos = Signal::derive(move || {
        let sel = state.interaction.selection().get()?;
        let scroll = state.view.scroll_offset().get();
        let zoom = state.view.zoom_level().get();
        let canvas_w = state.viewmode.spectrogram_canvas_width().get();

        let files = state.library.files().get();
        let idx = state.library.current_index().get()?;
        let file = files.get(idx)?;
        let time_res = file.spectrogram.time_resolution;
        let file_max_freq = file.spectrogram.max_freq;
        let min_freq = state.view.min_display_freq().get().unwrap_or(0.0);
        let max_freq = state.view.max_display_freq().get().unwrap_or(file_max_freq);

        let canvas_h = chart_canvas_box().height;

        selection_top_left(
            &sel, scroll, time_res, zoom, canvas_w, canvas_h, min_freq, max_freq,
            crate::view_3d::floor(state, canvas_w, canvas_h).as_ref(),
        )
    });

    let sel_details = Signal::derive(move || {
        let sel = state.interaction.selection().get()?;
        let d = sel.time_end - sel.time_start;
        if d < 0.0001 {
            return None;
        }
        let dur = crate::format_time::format_duration(d, 3);
        let freq_text = match (sel.freq_low, sel.freq_high) {
            (Some(fl), Some(fh)) => format!("{:.0} \u{2013} {:.0} kHz", fl / 1000.0, fh / 1000.0),
            _ => "\u{2014}".to_string(),
        };
        let has_freq = sel.freq_low.is_some() && sel.freq_high.is_some();
        Some((dur, freq_text, has_freq))
    });

    let has_freq_sig = Signal::derive(move || {
        state
            .interaction
            .selection()
            .get()
            .is_some_and(|s| s.freq_low.is_some() && s.freq_high.is_some())
    });

    let freq_text_sig = Signal::derive(move || {
        state
            .interaction
            .selection()
            .get()
            .and_then(|s| match (s.freq_low, s.freq_high) {
                (Some(fl), Some(fh)) => Some(format!(
                    "{:.0} \u{2013} {:.0} kHz",
                    fl / 1000.0,
                    fh / 1000.0
                )),
                _ => None,
            })
            .unwrap_or_else(|| "\u{2014}".to_string())
    });

    let matches_view_sig = Signal::derive(move || {
        let sel = match state.interaction.selection().get() {
            Some(s) => s,
            None => return false,
        };
        let (tlo, thi) = get_freq_bounds(&state);
        if thi <= tlo {
            return false;
        }
        match (sel.freq_low, sel.freq_high) {
            (Some(sl), Some(sh)) => (sl - tlo).abs() < 1.0 && (sh - thi).abs() < 1.0,
            _ => false,
        }
    });

    let contract_target_sig = Signal::derive(move || {
        let (lo, hi) = get_freq_bounds(&state);
        if hi > lo {
            fmt_freq_range(lo, hi)
        } else {
            String::new()
        }
    });

    let delay_region = Signal::derive(move || {
        let sel = state.interaction.selection().get()?;
        (sel.time_end - sel.time_start >= 0.0001).then_some(DelayRegion {
            time_start: sel.time_start,
            time_end: sel.time_end,
            freq_low: sel.freq_low,
            freq_high: sel.freq_high,
        })
    });

    let on_expand = Callback::new(move |_: ()| {
        if let Some(sel) = state.interaction.selection().get_untracked() {
            state.interaction.selection().set(Some(Selection {
                freq_low: None,
                freq_high: None,
                ..sel
            }));
        }
    });

    let on_contract = Callback::new(move |_: ()| {
        if let Some(sel) = state.interaction.selection().get_untracked() {
            let (lo, hi) = get_freq_bounds(&state);
            if hi > lo {
                state.interaction.selection().set(Some(Selection {
                    freq_low: Some(lo),
                    freq_high: Some(hi),
                    ..sel
                }));
            }
        }
    });

    // What the play button plays: the selection, when it has a length.
    let play_range = Signal::derive(move || {
        state
            .interaction
            .selection()
            .get()
            .filter(|s| s.time_end - s.time_start >= 0.0001)
    });

    let anchor = Memo::new(move |_| {
        let (x, y) = pos.get()?;
        let canvas_w = state.viewmode.spectrogram_canvas_width().get();
        Some(overflow_anchor(x, y, canvas_w, play_button_width(None)))
    });
    // The menu is made again only when it goes away and comes back. While it
    // moves with the view, text being typed in it stays.
    let shown = Memo::new(move |_| anchor.with(Option::is_some));

    view! {
        {move || {
            shown.get().then(|| view! {
                <div
                    class=move || anchor.get().map_or("", |a| a.1)
                    style=move || anchor.get().map_or_else(String::new, |a| a.0)
                >
                    <button
                        class="canvas-overflow-btn"
                        title="Selection options"
                        on:click=move |ev| {
                            ev.stop_propagation();
                            is_open.update(|v| *v = !*v);
                        }
                    >
                        "\u{22EF}"
                    </button>
                    {move || play_range.get().map(|range| view! {
                        <ItemPlayButton range=range annotation=None setting=None />
                        <ItemZoomButton range=range title="Zoom to the selection" />
                    })}

                    {move || is_open.get().then(|| {
                        view! {
                            <div
                                class="canvas-overflow-backdrop"
                                on:click=move |_| is_open.set(false)
                            ></div>
                            <div class="canvas-overflow-menu">
                                {move || {
                                    if let Some((dur, _freq_text, has_freq)) = sel_details.get() {
                                        let btn_label = if has_freq { "Annotate Region" } else { "Annotate Segment" };
                                        view! {
                                            <div class="canvas-overflow-info">
                                                <div>"Duration: " {dur}</div>
                                            </div>
                                            <FreqRow
                                                freq_text=freq_text_sig
                                                has_freq=has_freq_sig
                                                matches_view=matches_view_sig
                                                contract_target=contract_target_sig
                                                on_expand=on_expand
                                                on_contract=on_contract
                                            />
                                            <ChannelDelayRow region=delay_region />
                                            <div class="canvas-overflow-separator"></div>
                                            <button
                                                class="canvas-overflow-item"
                                                on:click=move |_| {
                                                    annotate_selection(&state);
                                                    is_open.set(false);
                                                }
                                            >
                                                {btn_label}
                                            </button>
                                            <button
                                                class="canvas-overflow-item"
                                                on:click=move |_| {
                                                    is_open.set(false);
                                                    open_export_panel(state);
                                                }
                                            >
                                                "Export\u{2026}"
                                            </button>
                                            <button
                                                class="canvas-overflow-item"
                                                on:click=move |_| {
                                                    is_open.set(false);
                                                    if let Some(sel) = state.interaction.selection().get_untracked() {
                                                        open_surface_3d(state, sel, get_freq_bounds(&state));
                                                    }
                                                }
                                            >
                                                "Open in 3D window"
                                            </button>
                                        }.into_any()
                                    } else {
                                        view! { <span></span> }.into_any()
                                    }
                                }}
                            </div>
                        }
                    })}
                </div>
            })
        }}
    }
}

/// "..." overflow button + dropdown for selected annotations.
#[component]
fn AnnotationOverflowMenu() -> impl IntoView {
    let state = expect_context::<AppState>();
    let is_open = state.interaction.annotation_overflow_open();

    // Reactive position: top-left corner of first selected annotation, in canvas coordinates
    let pos = Signal::derive(move || {
        let ids = state.annotations.selected_ids().get();
        if ids.is_empty() {
            return None;
        }
        let idx = state.library.current_index().get()?;
        let file_id = state.current_file_id_tracked()?;
        let store = state.annotations.store().get();
        let set = store.get(file_id)?;
        let ann = set.annotations.iter().find(|a| ids.contains(&a.id))?;

        let region = match &ann.kind {
            AnnotationKind::Region(r) => r,
            _ => return None,
        };

        let scroll = state.view.scroll_offset().get();
        let zoom = state.view.zoom_level().get();
        let canvas_w = state.viewmode.spectrogram_canvas_width().get();

        let files = state.library.files().get();
        let file = files.get(idx)?;
        let time_res = file.spectrogram.time_resolution;
        let file_max_freq = file.spectrogram.max_freq;
        let min_freq = state.view.min_display_freq().get().unwrap_or(0.0);
        let max_freq = state.view.max_display_freq().get().unwrap_or(file_max_freq);

        let canvas_h = chart_canvas_box().height;

        annotation_top_left(
            region.time_start,
            region.time_end,
            region.freq_high,
            scroll,
            time_res,
            zoom,
            canvas_w,
            canvas_h,
            min_freq,
            max_freq,
            crate::view_3d::floor(state, canvas_w, canvas_h).as_ref(),
        )
    });

    // What the menu shows of the annotation. A Memo, because the annotations
    // are also written to when they are saved: the menu would be built again,
    // and the text being typed into its "Play with" field would be lost.
    let ann_info = Memo::new(move |_| {
        let ids = state.annotations.selected_ids().get();
        if ids.len() != 1 {
            return None;
        }
        let file_id = state.current_file_id_tracked()?;
        let store = state.annotations.store().get();
        let set = store.get(file_id)?;
        let ann = set.annotations.iter().find(|a| a.id == ids[0])?;
        let is_default = ann.label_default.unwrap_or(false);
        match &ann.kind {
            AnnotationKind::Region(r) => {
                let d = r.time_end - r.time_start;
                let dur = if d > 0.0001 {
                    Some(crate::format_time::format_duration(d, 3))
                } else {
                    None
                };
                let freq_text = match (r.freq_low, r.freq_high) {
                    (Some(fl), Some(fh)) => {
                        format!("{:.0} \u{2013} {:.0} kHz", fl / 1000.0, fh / 1000.0)
                    }
                    _ => "\u{2014}".to_string(),
                };
                let has_freq = r.freq_low.is_some() && r.freq_high.is_some();
                Some((
                    ann.id.clone(),
                    r.label.clone(),
                    r.is_locked(),
                    true, // is_region
                    is_default,
                    ann.tags.clone(),
                    dur,
                    freq_text,
                    has_freq,
                ))
            }
            _ => Some((
                ann.id.clone(),
                None,
                false,
                false,
                is_default,
                ann.tags.clone(),
                None,
                "\u{2014}".to_string(),
                false,
            )),
        }
    });

    let delay_region = Memo::new(move |_| {
        let ids = state.annotations.selected_ids().get();
        if ids.len() != 1 {
            return None;
        }
        let file_id = state.current_file_id_tracked()?;
        let store = state.annotations.store().get();
        let ann = store
            .get(file_id)?
            .annotations
            .iter()
            .find(|a| a.id == ids[0])?;
        match &ann.kind {
            AnnotationKind::Region(r) if r.time_end - r.time_start >= 0.0001 => Some(DelayRegion {
                time_start: r.time_start,
                time_end: r.time_end,
                freq_low: r.freq_low,
                freq_high: r.freq_high,
            }),
            _ => None,
        }
    });

    let has_freq_sig = Signal::derive(move || ann_info.get().is_some_and(|info| info.8));
    let freq_text_sig = Signal::derive(move || {
        ann_info
            .get()
            .map(|info| info.7)
            .unwrap_or_else(|| "\u{2014}".to_string())
    });

    let matches_view_sig = Signal::derive(move || {
        let info = match ann_info.get() {
            Some(i) => i,
            None => return false,
        };
        if !info.8 {
            return false;
        }
        let (tlo, thi) = get_freq_bounds(&state);
        if thi <= tlo {
            return false;
        }
        // Re-read annotation freq
        let file_id = match state.current_file_id() {
            Some(i) => i,
            None => return false,
        };
        let store = state.annotations.store().get_untracked();
        let set = match store.get(file_id) {
            Some(s) => s,
            None => return false,
        };
        let ann = match set.annotations.iter().find(|a| a.id == info.0) {
            Some(a) => a,
            None => return false,
        };
        if let AnnotationKind::Region(r) = &ann.kind {
            if let (Some(fl), Some(fh)) = (r.freq_low, r.freq_high) {
                return (fl - tlo).abs() < 1.0 && (fh - thi).abs() < 1.0;
            }
        }
        false
    });

    let contract_target_sig = Signal::derive(move || {
        let (lo, hi) = get_freq_bounds(&state);
        if hi > lo {
            fmt_freq_range(lo, hi)
        } else {
            String::new()
        }
    });

    let on_expand = Callback::new(move |_: ()| {
        let ids = state.annotations.selected_ids().get_untracked();
        let file_id = match state.current_file_id() {
            Some(i) => i,
            None => return,
        };
        if ids.is_empty() {
            return;
        }
        state.snapshot_annotations();
        state.annotations.store().update(|store| {
            if let Some(set) = store.get_mut(file_id) {
                for ann in set.annotations.iter_mut() {
                    if ids.contains(&ann.id) {
                        if let AnnotationKind::Region(ref mut r) = ann.kind {
                            r.freq_low = None;
                            r.freq_high = None;
                            ann.modified_at = now_iso8601();
                        }
                    }
                }
            }
        });
        state.annotations.dirty().set(true);
    });

    let on_contract = Callback::new(move |_: ()| {
        let ids = state.annotations.selected_ids().get_untracked();
        let file_id = match state.current_file_id() {
            Some(i) => i,
            None => return,
        };
        if ids.is_empty() {
            return;
        }
        let (lo, hi) = get_freq_bounds(&state);
        if hi <= lo {
            return;
        }
        state.snapshot_annotations();
        state.annotations.store().update(|store| {
            if let Some(set) = store.get_mut(file_id) {
                for ann in set.annotations.iter_mut() {
                    if ids.contains(&ann.id) {
                        if let AnnotationKind::Region(ref mut r) = ann.kind {
                            r.freq_low = Some(lo);
                            r.freq_high = Some(hi);
                            ann.modified_at = now_iso8601();
                        }
                    }
                }
            }
        });
        state.annotations.dirty().set(true);
    });

    // What the play button plays, and the annotation's own play setting.
    let play_target = Memo::new(move |_| selected_annotations_play(state));

    // The one selected annotation's play setting and frequency range, for
    // the "Play with" row.
    let play_row = Memo::new(move |_| {
        let ids = state.annotations.selected_ids().get();
        if ids.len() != 1 {
            return None;
        }
        let file_id = state.current_file_id_tracked()?;
        state.annotations.store().with(|store| {
            let ann = store.get(file_id)?.annotations.iter().find(|a| a.id == ids[0])?;
            match &ann.kind {
                AnnotationKind::Region(r) => Some((
                    ann.id.clone(),
                    ann.play,
                    r.freq_low.zip(r.freq_high),
                )),
                _ => None,
            }
        })
    });

    let anchor = Memo::new(move |_| {
        // The label editor opens over this corner.
        if state.annotations.editing().get() {
            return None;
        }
        let (x, y) = pos.get()?;
        let canvas_w = state.viewmode.spectrogram_canvas_width().get();
        let play_w = play_button_width(play_target.get().and_then(|t| t.2));
        Some(overflow_anchor(x, y, canvas_w, play_w))
    });
    // As in the selection's menu: text being typed stays while it moves.
    let shown = Memo::new(move |_| anchor.with(Option::is_some));

    view! {
        {move || {
            shown.get().then(|| view! {
                <div
                    class=move || anchor.get().map_or("", |a| a.1)
                    style=move || anchor.get().map_or_else(String::new, |a| a.0)
                >
                    <button
                        class="canvas-overflow-btn"
                        title="Annotation options"
                        on:click=move |ev| {
                            ev.stop_propagation();
                            is_open.update(|v| *v = !*v);
                        }
                    >
                        "\u{22EF}"
                    </button>
                    {move || play_target.get().map(|(range, id, setting)| {
                        let zoom_title = if state.annotations.selected_ids().with(|ids| ids.len() > 1) {
                            "Zoom to the selected annotations"
                        } else {
                            "Zoom to the annotation"
                        };
                        view! {
                            <ItemPlayButton range=range annotation=Some(id) setting=setting />
                            <ItemZoomButton range=range title=zoom_title />
                        }
                    })}

                    {move || is_open.get().then(|| {
                        view! {
                            <div
                                class="canvas-overflow-backdrop"
                                on:click=move |_| is_open.set(false)
                            ></div>
                            <div class="canvas-overflow-menu">
                                {move || {
                                    let info = ann_info.get();
                                    if let Some((id, label, is_locked, is_region, label_is_default, tags, duration, _freq_text, _has_freq)) = info {
                                        let id_lock = id.clone();
                                        let id_del = id.clone();
                                        let lock_label = if is_locked { "\u{1F512} Unlock" } else { "\u{1F513} Lock" };
                                        let new_locked = !is_locked;

                                        view! {
                                            {label.map(|l| {
                                                let style = if label_is_default {
                                                    "font-weight: 600; color: #999; font-style: italic;"
                                                } else {
                                                    "font-weight: 600; color: #ccc;"
                                                };
                                                view! {
                                                    <div class="canvas-overflow-info">
                                                        <div style=style>{l}</div>
                                                    </div>
                                                }
                                            })}
                                            {duration.map(|d| view! {
                                                <div class="canvas-overflow-info"><div>"Duration: " {d}</div></div>
                                            })}
                                            <FreqRow
                                                freq_text=freq_text_sig
                                                has_freq=has_freq_sig
                                                matches_view=matches_view_sig
                                                contract_target=contract_target_sig
                                                on_expand=on_expand
                                                on_contract=on_contract
                                            />
                                            {move || play_row.get().map(|(id, play, band)| view! {
                                                <PlaySettingRow id=id play=play band=band />
                                            })}
                                            <ChannelDelayRow region=delay_region />
                                            {(!tags.is_empty()).then(move || view! {
                                                <div class="canvas-overflow-info" style="color: #8cf; font-size: 10px;">
                                                    {oversample_core::annotation_tags::display_all(&tags)}
                                                </div>
                                            })}
                                            <div class="canvas-overflow-info">
                                                <crate::components::annotation_storage::AnnotationStorage />
                                            </div>
                                            <div class="canvas-overflow-separator"></div>
                                            <button
                                                class="canvas-overflow-item"
                                                on:click=move |_| {
                                                    state.annotations.is_new_edit().set(false);
                                                    state.annotations.editing().set(true);
                                                    is_open.set(false);
                                                }
                                            >
                                                "\u{270E} Edit label & tags"
                                            </button>
                                            {is_region.then(move || {
                                                view! {
                                                    <button
                                                        class="canvas-overflow-item"
                                                        on:click=move |_| {
                                                            toggle_annotation_lock(state, &id_lock, new_locked);
                                                            is_open.set(false);
                                                        }
                                                    >
                                                        {lock_label}
                                                    </button>
                                                }
                                            })}
                                            {is_region.then(move || view! {
                                                <button
                                                    class="canvas-overflow-item"
                                                    on:click=move |_| {
                                                        is_open.set(false);
                                                        open_export_panel(state);
                                                    }
                                                >
                                                    "Export\u{2026}"
                                                </button>
                                            })}
                                            {move || delay_region.get().map(|r| view! {
                                                <button
                                                    class="canvas-overflow-item"
                                                    on:click=move |_| {
                                                        is_open.set(false);
                                                        let sel = Selection {
                                                            time_start: r.time_start,
                                                            time_end: r.time_end,
                                                            freq_low: r.freq_low,
                                                            freq_high: r.freq_high,
                                                        };
                                                        open_surface_3d(state, sel, get_freq_bounds(&state));
                                                    }
                                                >
                                                    "Open in 3D window"
                                                </button>
                                            })}
                                            // The Annotations overlay's switch, off; the
                                            // Layers menu turns it on again.
                                            <button
                                                class="canvas-overflow-item hide-overlay-item"
                                                on:click=move |_| {
                                                    is_open.set(false);
                                                    crate::overlays::Overlay::Annotations.set_shown(state, false);
                                                }
                                            >
                                                "Hide annotations"
                                            </button>
                                            <div class="canvas-overflow-separator"></div>
                                            <button
                                                class="canvas-overflow-item danger"
                                                on:click=move |_| {
                                                    delete_annotation(state, &id_del);
                                                    is_open.set(false);
                                                }
                                            >
                                                "\u{00D7} Delete"
                                            </button>
                                        }.into_any()
                                    } else {
                                        view! { <span></span> }.into_any()
                                    }
                                }}
                            </div>
                        }
                    })}
                </div>
            })
        }}
    }
}
