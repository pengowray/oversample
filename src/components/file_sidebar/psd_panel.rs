use crate::annotations::{
    now_iso8601, Annotation, AnnotationId, AnnotationKind, AnnotationSet, Group, Region,
};
use crate::audio::playback::selection_with_focus;
use crate::audio::source::DEFAULT_ANALYSIS_WINDOW_SECS;
use crate::dsp::psd::{self, PsdPeak, PsdResult};
use crate::focus_stack::FocusRange;
use crate::listen;
use crate::off;
use crate::state::store_fields::*;
use crate::state::{AppState, RightSidebarTab};
use leptos::prelude::*;
use std::sync::Arc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;

mod chart;
mod peak_table;

use chart::PsdChart;
use peak_table::PeakTable;

#[derive(Clone, Copy, Debug, PartialEq)]
enum PsdFreqRangeMode {
    Auto,
    All,
    Selection,
    BandFF,
}

/// Colors for peak markers (primary, then secondary peaks).
const PEAK_COLORS: &[&str] = &[
    "#ff4444", "#ff8844", "#ffaa44", "#44aaff", "#aa44ff", "#44ffaa", "#ff44aa", "#88ff44",
];

fn peak_color(i: usize) -> &'static str {
    PEAK_COLORS[i.min(PEAK_COLORS.len() - 1)]
}

fn hex_to_rgba(hex: &str, alpha: f64) -> String {
    let hex = hex.trim_start_matches('#');
    let r = u8::from_str_radix(&hex[0..2], 16).unwrap_or(255);
    let g = u8::from_str_radix(&hex[2..4], 16).unwrap_or(255);
    let b = u8::from_str_radix(&hex[4..6], 16).unwrap_or(255);
    format!("rgba({},{},{},{})", r, g, b, alpha)
}

/// A level in dB with one decimal and a real minus sign.
fn db_text(db: f64) -> String {
    format!("{db:.1}").replace('-', "\u{2212}")
}

/// A spectrum and the file it is of.
#[derive(Clone)]
struct FileSpectrum {
    file_id: u64,
    psd: PsdResult,
}

/// Whether the spectrum shown is not of the open file as it is read now: the
/// panel keeps the last one until the new one is ready. It is dimmed, and its
/// peaks can't be used on the open file. Tracked.
fn is_of_another_file(state: AppState, shown: &FileSpectrum) -> bool {
    let current = state.library.current_index().get();
    state.library.files().with(|files| {
        !current
            .and_then(|i| files.get(i))
            .is_some_and(|f| f.id == shown.file_id && f.audio.sample_rate == shown.psd.sample_rate)
    })
}

/// The HFR band that hearing `peak` of this spectrum needs.
fn band_of(psd: &PsdResult, peak: &PsdPeak) -> FocusRange {
    listen::band_around(
        &psd.power_db,
        peak,
        psd.freq_resolution,
        f64::from(psd.sample_rate) / 2.0,
    )
}

/// Finds the second press of a double-click or double-tap from `click`
/// events: browsers don't send `dblclick` for every double-tap.
#[derive(Clone, Copy)]
struct DoublePress(StoredValue<Option<(f64, f64, f64)>>);

impl DoublePress {
    /// As the double-tap on the frequency strip.
    const WINDOW_MS: f64 = 400.0;
    const REACH_PX: f64 = 30.0;

    fn new() -> Self {
        Self(StoredValue::new(None))
    }

    fn is_second(self, ev: &web_sys::MouseEvent) -> bool {
        // A button pressed with the keyboard, which gives no place.
        if ev.detail() == 0 {
            return false;
        }
        let now = js_sys::Date::now();
        let (x, y) = (f64::from(ev.client_x()), f64::from(ev.client_y()));
        let near = self.0.get_value().is_some_and(|(t, px, py)| {
            now - t < Self::WINDOW_MS && (x - px).hypot(y - py) < Self::REACH_PX
        });
        // `detail` counts a mouse's clicks by the computer's own
        // double-click time.
        let second = near || ev.detail() == 2;
        self.0.set_value((!second).then_some((now, x, y)));
        second
    }
}

/// `mousedown` handler: the second press of a double-click selects no text.
fn no_text_selection(ev: web_sys::MouseEvent) {
    if ev.detail() > 1 {
        ev.prevent_default();
    }
}

#[component]
pub(crate) fn PsdPanel() -> impl IntoView {
    let state = expect_context::<AppState>();

    let psd_result: RwSignal<Option<FileSpectrum>> = RwSignal::new(None);
    let stale = Memo::new(move |_| {
        psd_result.with(|r| r.as_ref().is_some_and(|r| is_of_another_file(state, r)))
    });
    let is_computing = RwSignal::new(false);
    let compute_gen = RwSignal::new(0u32);
    let analysis_is_full = RwSignal::new(false);
    let file_is_long = RwSignal::new(false);
    let using_selection = RwSignal::new(false);
    let log_scale = RwSignal::new(false);
    let freq_range_mode = RwSignal::new(PsdFreqRangeMode::Auto);

    // Why a button is off. "Sel" and "Band" stay on while chosen.
    let eq_off = move || off::psd_eq(state);
    let notch_off = move || off::psd_notch(state);
    let nr_off = move || off::psd_noise_reduction(state);
    let unless_chosen = move |mode: PsdFreqRangeMode, off: Option<off::Off>| {
        off.filter(|_| freq_range_mode.get() != mode)
    };
    let sel_off = move || unless_chosen(PsdFreqRangeMode::Selection, off::psd_selection(state));
    let band_off = move || unless_chosen(PsdFreqRangeMode::BandFF, off::psd_band(state));

    // Trigger recomputation when tab is active and inputs change
    Effect::new(move || {
        let tab = state.panels.right_tab().get();
        if tab != RightSidebarTab::Psd {
            // Clear hover overlays when leaving the tab
            if !state.psd.hover_freqs().get_untracked().is_empty() {
                state.psd.hover_freqs().set(Vec::new());
            }
            return;
        }

        state.library.files().track(); // subscribe without cloning the Vec
        let _idx = state.library.current_index().get();
        let _sel = state.interaction.selection().get();
        let _nfft = state.psd.nfft().get();
        let _eq = state.psd.apply_eq().get();
        let _notch = state.psd.apply_notch().get();
        let _nr = state.psd.apply_nr().get();
        let _fr = freq_range_mode.get();
        // Subscribe to selection/annotation changes when freq range mode cares
        let _ = state.interaction.selection().get();
        let _ = state.annotations.selected_ids().get();

        // Subscribe to relevant filter params when toggles are on
        if state.psd.apply_eq().get_untracked() {
            let _ = state.filter.enabled().get();
            let _ = state.filter.freq_low().get();
            let _ = state.filter.freq_high().get();
            let _ = state.filter.band_mode().get();
        }
        if state.psd.apply_notch().get_untracked() {
            let _ = state.notch.enabled().get();
            let _ = state.notch.bands().get();
        }
        if state.psd.apply_nr().get_untracked() {
            let _ = state.noise_reduce.enabled().get();
        }

        let files = state.library.files().get_untracked();
        let idx = state.library.current_index().get_untracked();
        if idx.and_then(|i| files.get(i)).is_none() {
            psd_result.set(None);
            is_computing.set(false);
            return;
        }

        // Yield to the browser before mutating the panel state so the
        // triggering UI event fully unwinds before any DOM is rebuilt.
        spawn_local(async move {
            yield_to_browser().await;
            start_psd_compute(
                state,
                psd_result,
                is_computing,
                compute_gen,
                analysis_is_full,
                file_is_long,
                using_selection,
                freq_range_mode,
                false,
            );
        });
    });

    // Annotate all peaks
    let annotate_peaks = move |_: web_sys::MouseEvent| {
        let result = psd_result
            .get_untracked()
            .filter(|_| !stale.get_untracked())
            .map(|r| r.psd);
        let file_idx = state.library.current_index().get_untracked();
        let selection = state.interaction.selection().get_untracked();
        if let (Some(psd), Some(idx)) = (result, file_idx) {
            if psd.peaks.is_empty() {
                return;
            }
            let time_start;
            let time_end;
            if let Some(sel) = selection {
                time_start = sel.time_start;
                time_end = sel.time_end;
            } else {
                time_start = 0.0;
                let files = state.library.files().get_untracked();
                time_end = files.get(idx).map(|f| f.audio.duration_secs).unwrap_or(0.0);
            }

            state.snapshot_annotations();

            let group_id = AnnotationId::new();
            let mut annotations = vec![Annotation {
                id: group_id.clone(),
                kind: AnnotationKind::Group(Group {
                    label: Some("PSD Analysis".to_string()),
                    color: None,
                    collapsed: Some(false),
                }),
                created_at: now_iso8601(),
                modified_at: now_iso8601(),
                notes: Some(format!(
                    "NFFT={}, {} frames, {} peaks",
                    psd.nfft,
                    psd.frame_count,
                    psd.peaks.len()
                )),
                parent_id: None,
                sort_order: None,
                tags: Vec::new(),
                label_default: None,
                play: None,
                unknown: Default::default(),
            }];

            // Add selection bounds as the first child annotation
            if let Some(sel) = selection {
                if let (Some(flo), Some(fhi)) = (sel.freq_low, sel.freq_high) {
                    annotations.push(Annotation {
                        id: AnnotationId::new(),
                        kind: AnnotationKind::Region(Region {
                            time_start,
                            time_end,
                            freq_low: Some(flo),
                            freq_high: Some(fhi),
                            label: Some(format!(
                                "Selection {:.1}\u{2013}{:.1} kHz",
                                flo / 1000.0,
                                fhi / 1000.0
                            )),
                            color: Some("#ffcc33".to_string()),
                            locked: None,
                        }),
                        created_at: now_iso8601(),
                        modified_at: now_iso8601(),
                        notes: None,
                        parent_id: Some(group_id.clone()),
                        sort_order: Some(-1.0),
                        tags: Vec::new(),
                        label_default: None,
                        play: None,
                        unknown: Default::default(),
                    });
                }
            }

            for (i, peak) in psd.peaks.iter().enumerate() {
                let sort = i as f64 * 3.0;
                let color = peak_color(i).to_string();

                // Peak frequency region
                let peak_half_bw = psd.freq_resolution;
                annotations.push(Annotation {
                    id: AnnotationId::new(),
                    kind: AnnotationKind::Region(Region {
                        time_start,
                        time_end,
                        freq_low: Some((peak.freq_hz - peak_half_bw).max(0.0)),
                        freq_high: Some(peak.freq_hz + peak_half_bw),
                        label: Some(format!(
                            "F{} {:.1} kHz ({:.1} dB)",
                            i + 1,
                            peak.freq_hz / 1000.0,
                            peak.power_db
                        )),
                        color: Some(color.clone()),
                        locked: None,
                    }),
                    created_at: now_iso8601(),
                    modified_at: now_iso8601(),
                    notes: None,
                    parent_id: Some(group_id.clone()),
                    sort_order: Some(sort),
                    tags: Vec::new(),
                    label_default: None,
                    play: None,
                    unknown: Default::default(),
                });

                if let Some((lo, hi)) = peak.bw_6db {
                    annotations.push(Annotation {
                        id: AnnotationId::new(),
                        kind: AnnotationKind::Region(Region {
                            time_start,
                            time_end,
                            freq_low: Some(lo),
                            freq_high: Some(hi),
                            label: Some(format!("F{} -6 dB: {:.1} kHz", i + 1, (hi - lo) / 1000.0)),
                            color: Some("#44aa66".to_string()),
                            locked: None,
                        }),
                        created_at: now_iso8601(),
                        modified_at: now_iso8601(),
                        notes: None,
                        parent_id: Some(group_id.clone()),
                        sort_order: Some(sort + 1.0),
                        tags: Vec::new(),
                        label_default: None,
                        play: None,
                        unknown: Default::default(),
                    });
                }

                if let Some((lo, hi)) = peak.bw_10db {
                    annotations.push(Annotation {
                        id: AnnotationId::new(),
                        kind: AnnotationKind::Region(Region {
                            time_start,
                            time_end,
                            freq_low: Some(lo),
                            freq_high: Some(hi),
                            label: Some(format!(
                                "F{} -10 dB: {:.1} kHz",
                                i + 1,
                                (hi - lo) / 1000.0
                            )),
                            color: Some("#aaaa44".to_string()),
                            locked: None,
                        }),
                        created_at: now_iso8601(),
                        modified_at: now_iso8601(),
                        notes: None,
                        parent_id: Some(group_id.clone()),
                        sort_order: Some(sort + 2.0),
                        tags: Vec::new(),
                        label_default: None,
                        play: None,
                        unknown: Default::default(),
                    });
                }
            }

            if let Some(file_id) = state.file_id_at(idx) {
                state.annotations.store().update(|store| {
                    let set = store.entry_or_insert_with(file_id, || {
                        state
                            .library
                            .files()
                            .with_untracked(|files| {
                                files.get(idx).map(|f| {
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
                            })
                            .unwrap_or_else(|| {
                                AnnotationSet::new(crate::file_identity::identity_layer1("", 0))
                            })
                    });
                    for ann in annotations {
                        set.annotations.push(ann);
                    }
                });
            }
            state.annotations.dirty().set(true);
            state.annotations.visible().set(true);
            state.show_info_toast("PSD peaks annotated");
        }
    };

    // Clear hover when mouse leaves the panel
    let on_panel_leave = move |_: web_sys::MouseEvent| {
        state.psd.hover_freqs().set(Vec::new());
    };

    view! {
        <div class="sidebar-panel" on:mouseleave=on_panel_leave>
            // Controls
            <div class="setting-group">
                <div class="setting-group-title">"Power Spectral Density (PSD)"</div>
                <div class="psd-controls-row">
                    <label class="setting-label">"NFFT:"</label>
                    <select
                        class="psd-nfft-select"
                        on:change=move |ev: web_sys::Event| {
                            let target = ev.target().unwrap();
                            let select: web_sys::HtmlSelectElement = target.unchecked_into();
                            if let Ok(val) = select.value().parse::<usize>() {
                                state.psd.nfft().set(val);
                            }
                        }
                    >
                        {[256, 512, 1024, 2048, 4096].iter().map(|&n| {
                            let selected = move || state.psd.nfft().get() == n;
                            view! {
                                <option value=n.to_string() selected=selected>{n.to_string()}</option>
                            }
                        }).collect::<Vec<_>>()}
                    </select>
                    // Log / Linear radio buttons
                    <div class="psd-btn-group" style="margin-left:auto">
                        <button
                            class=move || if !log_scale.get() { "psd-btn psd-btn-active" } else { "psd-btn" }
                            on:click=move |_| log_scale.set(false)
                            title="Linear frequency scale"
                        >"Linear"</button>
                        <button
                            class=move || if log_scale.get() { "psd-btn psd-btn-active" } else { "psd-btn" }
                            on:click=move |_| log_scale.set(true)
                            title="Logarithmic frequency scale"
                        >"Log"</button>
                    </div>
                </div>
            </div>

            // Filter toggle buttons + Freq range
            <div class="psd-filter-toggles">
                <div class="psd-btn-group">
                    <button
                        class=move || {
                            if eq_off().is_some() { "psd-btn psd-btn-disabled" }
                            else if state.psd.apply_eq().get() { "psd-btn psd-btn-active" }
                            else { "psd-btn" }
                        }
                        aria-disabled=move || off::aria(eq_off())
                        on:click=move |ev| {
                            if !off::refused(state, &ev, eq_off) {
                                state.psd.apply_eq().update(|v| *v = !*v);
                            }
                        }
                        title=move || off::title(state, "Apply EQ filter to PSD", eq_off())
                    >"EQ"</button>
                    <button
                        class=move || {
                            if notch_off().is_some() { "psd-btn psd-btn-disabled" }
                            else if state.psd.apply_notch().get() { "psd-btn psd-btn-active" }
                            else { "psd-btn" }
                        }
                        aria-disabled=move || off::aria(notch_off())
                        on:click=move |ev| {
                            if !off::refused(state, &ev, notch_off) {
                                state.psd.apply_notch().update(|v| *v = !*v);
                            }
                        }
                        title=move || off::title(state, "Apply notch filter to PSD", notch_off())
                    >"Notch"</button>
                    <button
                        class=move || {
                            if nr_off().is_some() { "psd-btn psd-btn-disabled" }
                            else if state.psd.apply_nr().get() { "psd-btn psd-btn-active" }
                            else { "psd-btn" }
                        }
                        aria-disabled=move || off::aria(nr_off())
                        on:click=move |ev| {
                            if !off::refused(state, &ev, nr_off) {
                                state.psd.apply_nr().update(|v| *v = !*v);
                            }
                        }
                        title=move || off::title(state, "Apply noise reduction to PSD", nr_off())
                    >"NR"</button>
                </div>
                <span class="psd-controls-sep"></span>
                <label class="setting-label" style="font-size:10px;color:#888">"Freq range"</label>
                <div class="psd-btn-group">
                    <button
                        class=move || if freq_range_mode.get() == PsdFreqRangeMode::Auto { "psd-btn psd-btn-active" } else { "psd-btn" }
                        on:click=move |_| freq_range_mode.set(PsdFreqRangeMode::Auto)
                        title="Auto: use selection if available, otherwise use band range"
                    >"Auto"</button>
                    <button
                        class=move || if freq_range_mode.get() == PsdFreqRangeMode::All { "psd-btn psd-btn-active" } else { "psd-btn" }
                        on:click=move |_| freq_range_mode.set(PsdFreqRangeMode::All)
                        title="No frequency range restriction for peak detection"
                    >"All"</button>
                    <button
                        class=move || {
                            let mode = freq_range_mode.get();
                            let band = off::selected_band(state);
                            let has_sel = band.is_some();
                            // The peak search uses the selection that has the focus.
                            let in_use = band
                                .is_some_and(|(kind, _)| listen::selection_focus(state) == Some(kind));
                            if mode == PsdFreqRangeMode::Selection && in_use { "psd-btn psd-btn-active" }
                            else if mode == PsdFreqRangeMode::Selection { "psd-btn psd-btn-active psd-btn-dimmed" }
                            else if !has_sel { "psd-btn psd-btn-disabled" }
                            else { "psd-btn" }
                        }
                        aria-disabled=move || off::aria(sel_off())
                        on:click=move |ev| {
                            if !off::refused(state, &ev, sel_off) {
                                if let Some((kind, _)) = untrack(|| off::selected_band(state)) {
                                    state.interaction.active_focus().set(Some(kind));
                                }
                                freq_range_mode.set(PsdFreqRangeMode::Selection);
                            }
                        }
                        title=move || off::title(
                            state,
                            "Use selection or selected annotation frequency range",
                            off::psd_selection(state),
                        )
                    >"Sel"</button>
                    <button
                        class=move || {
                            let mode = freq_range_mode.get();
                            let has_ff = off::psd_band(state).is_none();
                            if mode == PsdFreqRangeMode::BandFF && has_ff { "psd-btn psd-btn-active" }
                            else if mode == PsdFreqRangeMode::BandFF { "psd-btn psd-btn-active psd-btn-dimmed" }
                            else if !has_ff { "psd-btn psd-btn-disabled" }
                            else { "psd-btn" }
                        }
                        aria-disabled=move || off::aria(band_off())
                        on:click=move |ev| {
                            if !off::refused(state, &ev, band_off) {
                                freq_range_mode.set(PsdFreqRangeMode::BandFF);
                            }
                        }
                        title=move || off::title(state, "Use band range", off::psd_band(state))
                    >"Band"</button>
                </div>
            </div>

            // Scope badge — uses fixed-height container to prevent layout shift
            <div class="psd-status-row">
            {move || {
                if is_computing.get() {
                    view! { <span class="psd-status-text">"Computing\u{2026}"</span> }.into_any()
                } else if using_selection.get() && psd_result.get().is_some() {
                    view! { <span class="analysis-scope-badge">"Selection"</span> }.into_any()
                } else if file_is_long.get() && !analysis_is_full.get() && psd_result.get().is_some() {
                    view! {
                        <span class="analysis-scope-badge">"First 30s"</span>
                        <button
                            class="analysis-full-btn"
                            on:click=move |_| {
                                spawn_local(async move {
                                    yield_to_browser().await;
                                    start_psd_compute(
                                        state,
                                        psd_result,
                                        is_computing,
                                        compute_gen,
                                        analysis_is_full,
                                        file_is_long,
                                        using_selection,
                                        freq_range_mode,
                                        true,
                                    );
                                });
                            }
                        >
                            "Analyze full file"
                        </button>
                    }.into_any()
                } else if analysis_is_full.get() && file_is_long.get() && psd_result.get().is_some() {
                    view! { <span class="analysis-scope-badge analysis-scope-full">"Full file"</span> }.into_any()
                } else if psd_result.get().is_none() && !is_computing.get() {
                    let has_file = {
                        let files = state.library.files().get();
                        let idx = state.library.current_index().get();
                        idx.and_then(|i| files.get(i)).is_some()
                    };
                    if !has_file {
                        view! { <span class="psd-status-text">"No file loaded"</span> }.into_any()
                    } else {
                        view! { <span></span> }.into_any()
                    }
                } else {
                    view! { <span></span> }.into_any()
                }
            }}
            </div>

            // PSD Chart
            {move || {
                let result = psd_result.get();
                let is_log = log_scale.get();
                if let Some(FileSpectrum { psd, .. }) = result {
                    view! {
                        <PsdChart psd=psd log_scale=is_log stale=stale />
                    }.into_any()
                } else {
                    view! { <span></span> }.into_any()
                }
            }}

            // Peak table + annotate button
            {move || {
                let result = psd_result.get();
                match result {
                    None => view! { <span></span> }.into_any(),
                    Some(FileSpectrum { psd, .. }) => {
                        let frames_text = format!("{} frames, {:.1} Hz/bin", psd.frame_count, psd.freq_resolution);

                        view! {
                            <div class="setting-group">
                                <div class="setting-group-title">"Peaks"</div>
                                <PeakTable psd=psd stale=stale />
                                <div class="psd-meta-text">{frames_text}</div>
                                <button
                                    class="analysis-full-btn"
                                    style="margin-top:4px"
                                    disabled=stale
                                    on:click=annotate_peaks
                                    title="Add peak frequency and bandwidth annotations for all peaks"
                                >
                                    "Add peak annotations"
                                </button>
                            </div>
                        }.into_any()
                    }
                }
            }}
        </div>
    }
}

/// The frequencies that peaks are looked for in, or None for all. Setting the
/// HFR band around a peak does not change them. Tracked.
fn searched_freqs(state: AppState, mode: PsdFreqRangeMode) -> Option<(f64, f64)> {
    let selected = || {
        let s = selection_with_focus(&state, listen::selection_focus(state)?)?;
        s.freq_low.zip(s.freq_high).filter(|(lo, hi)| lo < hi)
    };
    let band = || {
        let (lo, hi) = (
            state.filter.freq_low().get(),
            state.filter.freq_high().get(),
        );
        (state.viewmode.hfr_enabled().get() && lo < hi).then_some((lo, hi))
    };
    match mode {
        PsdFreqRangeMode::All => None,
        PsdFreqRangeMode::Selection => selected(),
        PsdFreqRangeMode::BandFF => band(),
        PsdFreqRangeMode::Auto => selected().or_else(|| {
            // A band set around one peak would leave out all the others.
            if state.filter.band_ff_mark().get().is_some() {
                listen::band_before(state).map(|r| (r.lo, r.hi))
            } else {
                band()
            }
        }),
    }
}

#[allow(clippy::too_many_arguments)]
fn start_psd_compute(
    state: AppState,
    psd_result: RwSignal<Option<FileSpectrum>>,
    is_computing: RwSignal<bool>,
    compute_gen: RwSignal<u32>,
    analysis_is_full: RwSignal<bool>,
    file_is_long: RwSignal<bool>,
    using_selection: RwSignal<bool>,
    freq_range_mode: RwSignal<PsdFreqRangeMode>,
    full_file: bool,
) {
    let files = state.library.files().get_untracked();
    let idx = state.library.current_index().get_untracked();
    let file = idx.and_then(|i| files.get(i).cloned());
    let Some(file) = file else {
        return;
    };

    // Don't clear psd_result to None here — setting it synchronously inside
    // the Effect cascade tears down the peak-table DOM (and its event-handler
    // closures) while Leptos is still processing the triggering event, which
    // causes "closure invoked recursively or after being dropped".
    // Instead, keep the old result visible until the new one arrives.
    is_computing.set(true);
    compute_gen.update(|g| *g += 1);
    // `try_get_untracked`: start_psd_compute runs from a spawn_local after a
    // yield, so the panel can be disposed (right-sidebar tab switch) before we
    // get here; reading a disposed signal would panic. The rest of this fn is
    // synchronous, so this single guard protects the later local reads too.
    let Some(generation) = compute_gen.try_get_untracked() else {
        return;
    };

    let sample_rate = file.audio.sample_rate;
    let file_id = file.id;
    let total = file.audio.source.total_samples() as usize;
    if total == 0 {
        psd_result.set(None);
        is_computing.set(false);
        return;
    }

    let nfft = state.psd.nfft().get_untracked();
    let apply_eq = state.psd.apply_eq().get_untracked();
    let apply_notch = state.psd.apply_notch().get_untracked();
    let apply_nr = state.psd.apply_nr().get_untracked();

    // Determine sample range
    let selection = state.interaction.selection().get_untracked();
    let (start_sample, end_sample, is_sel) = if let Some(sel) = selection {
        let s = (sel.time_start * sample_rate as f64) as usize;
        let e = ((sel.time_end * sample_rate as f64) as usize).min(total);
        (s, e, true)
    } else {
        let max_samples = (DEFAULT_ANALYSIS_WINDOW_SECS * sample_rate as f64) as usize;
        let is_long = total > max_samples;
        file_is_long.set(is_long);
        if full_file || !is_long {
            analysis_is_full.set(true);
            (0, total, false)
        } else {
            analysis_is_full.set(false);
            (0, max_samples, false)
        }
    };
    using_selection.set(is_sel);

    let mode = freq_range_mode.get_untracked();
    let peak_freq_range = untrack(|| searched_freqs(state, mode));

    let source = file.audio.source.clone();
    let view = source.measured_view(state.viewmode.channel_view().get_untracked());
    let live = move || compute_gen.try_get_untracked() == Some(generation);

    spawn_local(async move {
        // A streamed file's samples are loaded a piece at a time. If a piece
        // can't be loaded, the spectrum is of the part before it.
        let Some(samples) = crate::audio::piece_read::read_views_in_pieces(
            source.as_ref(),
            &[view],
            start_sample as u64,
            end_sample.saturating_sub(start_sample),
            live,
        )
        .await
        .and_then(|views| views.into_iter().next()) else {
            return;
        };
        let samples = Arc::new(apply_psd_filters(
            state,
            samples,
            sample_rate,
            apply_notch,
            apply_nr,
            apply_eq,
        ));
        let result = psd::compute_psd_async(
            &samples,
            sample_rate,
            nfft,
            peak_freq_range,
            crate::canvas::tile_cache::yield_to_browser,
            // `try_get_untracked`: this is polled mid-await across many frames; if
            // the panel is disposed (tab switch) treat it as cancelled rather
            // than panicking on the disposed signal.
            &move || compute_gen.try_get_untracked() != Some(generation),
        )
        .await;
        if compute_gen.try_get_untracked() != Some(generation) {
            return;
        }
        if let Some(psd) = result {
            psd_result.set(Some(FileSpectrum { file_id, psd }));
        }
        is_computing.set(false);
    });
}

/// The PSD's samples after the playback filters it was asked to include.
fn apply_psd_filters(
    state: AppState,
    mut samples: Vec<f32>,
    sample_rate: u32,
    apply_notch: bool,
    apply_nr: bool,
    apply_eq: bool,
) -> Vec<f32> {
    if apply_notch && state.notch.enabled().get_untracked() {
        let bands = state.notch.bands().get_untracked();
        if !bands.is_empty() {
            samples = crate::dsp::notch::apply_notch_filters(&samples, sample_rate, &bands);
        }
    }

    if apply_nr && state.noise_reduce.enabled().get_untracked() {
        if let Some(nf) = state.noise_reduce.floor().get_untracked() {
            let strength = state.noise_reduce.strength().get_untracked();
            samples = crate::dsp::spectral_sub::apply_spectral_subtraction(
                &samples,
                sample_rate,
                &nf,
                strength,
                0.01,
            );
        }
    }

    if apply_eq && state.filter.enabled().get_untracked() {
        let freq_low = state.filter.freq_low().get_untracked();
        let freq_high = state.filter.freq_high().get_untracked();
        let db_below = state.filter.db_below().get_untracked();
        let db_selected = state.filter.db_selected().get_untracked();
        let db_harmonics = state.filter.db_harmonics().get_untracked();
        let db_above = state.filter.db_above().get_untracked();
        let band_mode = state.filter.band_mode().get_untracked();
        samples = crate::dsp::filters::apply_eq_filter(
            &samples,
            sample_rate,
            freq_low,
            freq_high,
            db_below,
            db_selected,
            db_harmonics,
            db_above,
            band_mode,
        );
    }
    samples
}

async fn yield_to_browser() {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        let win = web_sys::window().unwrap();
        let cb = wasm_bindgen::closure::Closure::once_into_js(move || {
            let _ = resolve.call0(&JsValue::NULL);
        });
        let _ = win.set_timeout_with_callback_and_timeout_and_arguments_0(cb.unchecked_ref(), 0);
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}
