// Range dropdown button — sits to the right of the BAND/HFR cell on the
// Hearing Bar.
//
//   • When HFR is off, shows "OFF" in dim grey (matches the dim "HFR" on
//     the toggle cell).
//   • When HFR is on, shows the active band range (e.g. "45.0–120.0 kHz"
//     — the text that used to live in the BAND cell itself).
//   • Clicking opens the band-presets dropdown (All, bat-book file
//     species, bat-book selected species, focus/selection/annotation,
//     lowest bat frequency and up, Audible, None).
//
// Replaces the previous `HfrButton` combo, whose left half (the HFR
// toggle) has moved to the BAND cell — see [BandHfrCell] in hearing_bar.rs.

use crate::components::layer_panel::toggle_panel;
use crate::state::store_fields::*;
use leptos::prelude::*;

use crate::bat_book::band::{self, SpeciesBand};
use crate::components::popup::{Align, PopupPanel, Side};
use crate::focus_stack::FocusRange;
use crate::state::{ActiveFocus, AppState, LayerPanel};

fn layer_opt_class(active: bool, disabled: bool) -> &'static str {
    if disabled {
        "layer-panel-opt disabled"
    } else if active {
        "layer-panel-opt sel"
    } else {
        "layer-panel-opt"
    }
}

/// Format Hz as a kHz string for the Range button label: drop ".0" for
/// whole-kHz values (40 kHz, not 40.0 kHz); keep one decimal otherwise.
fn fmt_khz(hz: f64) -> String {
    let khz = hz / 1000.0;
    if (khz - khz.round()).abs() < 0.05 {
        format!("{}", khz.round() as i32)
    } else {
        format!("{:.1}", khz)
    }
}

/// Nyquist for the *currently relevant* signal source. When listening or
/// recording, the live waterfall has the most up-to-date sample rate (USB
/// devices can re-negotiate after the AppState signal is first set).
pub(crate) fn nyquist_for_current(state: AppState) -> f64 {
    let is_mic_active =
        state.mic.recording().get_untracked() || state.mic.listening().get_untracked();
    if is_mic_active && crate::canvas::live_waterfall::is_active() {
        crate::canvas::live_waterfall::max_freq()
    } else {
        state.active_nyquist()
    }
}

/// Apply a band preset: set the BandFF range and ensure HFR is enabled.
fn apply_band(state: AppState, lo: f64, hi: f64) {
    state.set_band_ff_range(lo, hi);
    if !state.viewmode.focus_stack().get_untracked().hfr_enabled() {
        state.toggle_hfr();
    }
    state.panels.layer_panel_open().set(None);
}

fn clear_band(state: AppState) {
    state.set_band_ff_range(0.0, 0.0);
    if state.viewmode.focus_stack().get_untracked().hfr_enabled() {
        state.toggle_hfr();
    }
    state.panels.layer_panel_open().set(None);
}

/// Subscribes the calling memo to the current file and its metadata, which
/// give the recording's highest frequency and its species.
///
/// The Band presets rows and the Range button's label read the file through
/// memos that call this. The file list changes many times a second while
/// recording or listening, and a memo passes a change on only when its value
/// changes, so the rows are rebuilt only when what they show changes.
fn track_file(state: AppState) {
    state.library.current_index().track();
    state.library.files().track();
}

/// The species the current file is labelled with, set against the
/// current highest frequency.
fn file_species_band(state: AppState) -> Option<SpeciesBand> {
    file_species_band_in(state, nyquist_for_current(state))
}

/// [`file_species_band`] for a file whose highest frequency is `nyquist`.
fn file_species_band_in(state: AppState, nyquist: f64) -> Option<SpeciesBand> {
    let idx = state.library.current_index().get_untracked()?;
    let favourites = state.bat_book.favourites().get_untracked();
    state
        .library
        .files()
        .with_untracked(|files| band::file_species(files.get(idx)?, &favourites, nyquist))
}

/// Range from whichever of selection / annotation / frequency-focus is
/// the active focus right now (only one can be active at a time).
fn focused_range(state: AppState) -> Option<(f64, f64)> {
    match state.interaction.active_focus().get_untracked() {
        Some(ActiveFocus::TransientSelection) => {
            let sel = state.interaction.selection().get_untracked()?;
            match (sel.freq_low, sel.freq_high) {
                (Some(lo), Some(hi)) if hi > lo => Some((lo, hi)),
                _ => None,
            }
        }
        Some(ActiveFocus::Annotations) => state.selected_annotation_focus_range(),
        Some(ActiveFocus::FrequencyFocus) => {
            let r = state
                .viewmode
                .focus_stack()
                .get_untracked()
                .effective_range();
            if r.is_active() {
                Some((r.lo, r.hi))
            } else {
                None
            }
        }
        None => None,
    }
}

/// Where the file's auto-matched species name came from, for the preset
/// sub-line. Mirrors `auto_resolve::get_scientific_name`'s priority order.
fn file_species_source(state: AppState) -> Option<String> {
    let files = state.library.files().get_untracked();
    let idx = state.library.current_index().get_untracked()?;
    let file = files.get(idx)?;
    if let Some(meta) = &file.site_metadata {
        if meta
            .fields
            .iter()
            .any(|(k, v)| k == "Scientific name" && !v.is_empty())
        {
            return Some(format!("{}: species", meta.site.name()));
        }
    }
    if let Some(guano) = &file.audio.metadata.guano {
        if guano
            .fields
            .iter()
            .any(|(k, v)| k == "Species|Manual" && !v.is_empty())
        {
            return Some("GUANO: Species (Manual)".to_string());
        }
        if guano
            .fields
            .iter()
            .any(|(k, v)| k == "Species|Auto" && !v.is_empty())
        {
            return Some("GUANO: Species (Auto)".to_string());
        }
    }
    None
}

/// The species selected in the bat book, set against the current highest
/// frequency.
fn selected_species_band(state: AppState) -> Option<SpeciesBand> {
    band::selection(state, nyquist_for_current(state))
}

/// A species row in Band presets: the species with its own call range, where
/// the species came from, and, when the recording can't hold the whole
/// range, the band the row sets or why the row is off. The reason is on the
/// row because phones show no tooltips. `current` gives the species again
/// when the row is clicked.
fn species_row(
    state: AppState,
    species: Option<SpeciesBand>,
    source: Option<String>,
    empty_label: &'static str,
    current: fn(AppState) -> Option<SpeciesBand>,
) -> impl IntoView {
    let band = species.as_ref().and_then(|s| s.band);
    let disabled = band.is_none();
    let (main, note) = match &species {
        Some(s) => (s.label(), s.menu_note()),
        None => (empty_label.to_string(), None),
    };
    let has_note = note.is_some();
    view! {
        <button
            class=move || {
                let class = layer_opt_class(
                    band.is_some_and(|b| band_selected(state, b.lo, b.hi)),
                    disabled,
                );
                if has_note { format!("{class} has-note") } else { class.to_string() }
            }
            disabled=disabled
            on:click=move |_| {
                if let Some(b) = current(state).and_then(|s| s.band) {
                    apply_band(state, b.lo, b.hi);
                }
            }
        >
            <span class="preset-main">{main}</span>
            {source.map(|s| view! { <span class="preset-sub">{s}</span> })}
            {note.map(|n| view! { <span class="preset-note">{n}</span> })}
        </button>
    }
}

/// True when HFR is on and the current BandFF range matches `(lo, hi)` — used
/// to tick the preset the active band came from. 50 Hz tolerance absorbs
/// rounding in display/storage.
fn band_selected(state: AppState, lo: f64, hi: f64) -> bool {
    if !state.viewmode.hfr_enabled().get() {
        return false;
    }
    let clo = state.filter.band_ff_freq_lo().get();
    let chi = state.filter.band_ff_freq_hi().get();
    (clo - lo).abs() < 50.0 && (chi - hi).abs() < 50.0
}

/// The two species rows of Band presets: the recording's own species and
/// the bat book's selection. A component, so its memos exist only while the
/// menu is open.
///
/// The rows read state untracked (the bat book's own code calls the same
/// functions right after it changes the selection), so the memos subscribe
/// them. Without that the rows kept the values they had when the menu
/// opened, while a click on a bat book chip changed the selection under the
/// open menu.
#[component]
fn SpeciesRows(top_hz: Memo<f64>) -> impl IntoView {
    let state = expect_context::<AppState>();
    let file_species = Memo::new(move |_| {
        let nyquist = top_hz.get();
        track_file(state);
        state.bat_book.favourites().track();
        file_species_band_in(state, nyquist)
    });
    let selected = Memo::new(move |_| {
        let nyquist = top_hz.get();
        state.bat_book.selected_ids().track();
        state.bat_book.region().track();
        band::selection(state, nyquist)
    });
    view! {
        // ── File species (auto-matched from metadata) ──
        {move || {
            let species = file_species.get();
            let source = species.as_ref().and_then(|_| file_species_source(state));
            species_row(state, species, source, "Bat book: file species", file_species_band)
        }}

        // ── Bat book selection (current page) ──
        // Left out when the selection is the recording's own species, which
        // the bat book selects when it opens: the row above already has that
        // species, with the same range and note.
        {move || {
            let species = selected.get();
            let file_ids = file_species.with(|f| f.as_ref().map(|f| f.ids.clone()));
            if species.as_ref().is_some_and(|s| Some(&s.ids) == file_ids.as_ref()) {
                return None;
            }
            let source = species.as_ref().map(|_| "Bat book: current page".to_string());
            Some(species_row(
                state,
                species,
                source,
                "Bat book: selected species",
                selected_species_band,
            ))
        }}
    }
}

#[component]
pub fn RangeButton() -> impl IntoView {
    let state = expect_context::<AppState>();
    // The recording's highest frequency, for the label and the menu.
    let top_hz = Memo::new(move |_| {
        track_file(state);
        nyquist_for_current(state)
    });

    let is_open = Signal::derive(move || {
        state.panels.layer_panel_open().get() == Some(LayerPanel::BandPresets)
    });
    let no_file = move || state.no_recording_open();

    let btn_class = Signal::derive(move || {
        let mut s = String::from("layer-btn range-btn lock-grow");
        if state.viewmode.hfr_enabled().get() {
            s.push_str(" hfr-on");
        } else {
            s.push_str(" hfr-off");
        }
        if is_open.get() {
            s.push_str(" open");
        }
        if no_file() {
            s.push_str(" disabled");
        }
        s
    });

    let label = Signal::derive(move || {
        if !state.viewmode.hfr_enabled().get() {
            return "OFF".to_string();
        }
        let lo = state.filter.band_ff_freq_lo().get();
        let hi = state.filter.band_ff_freq_hi().get();
        if hi > lo {
            // A band that ends at the recording's highest frequency ends
            // where Band presets' All row says the recording does: 22.05 kHz
            // for a 44.1 kHz file, not 22.1 kHz.
            let hi_text = if (hi - top_hz.get()).abs() < 1.0 {
                crate::format_units::khz_value(hi.round() as i64, 3)
            } else {
                fmt_khz(hi)
            };
            format!("{}\u{2013}{} kHz", fmt_khz(lo), hi_text)
        } else {
            "\u{2014}".to_string() // em-dash placeholder
        }
    });

    let toggle = move |_: web_sys::MouseEvent| {
        if no_file() {
            return;
        }
        toggle_panel(&state, LayerPanel::BandPresets);
    };

    let row_ref = NodeRef::<leptos::html::Div>::new();

    view! {
        <div node_ref=row_ref class="range-btn-row"
            on:click=|ev: web_sys::MouseEvent| ev.stop_propagation()
            on:touchstart=|ev: web_sys::TouchEvent| ev.stop_propagation()
        >
            <button class=move || btn_class.get()
                title="Band range / presets"
                on:click=toggle
            >
                <span class="range-btn-label">{move || label.get()}</span>
                <span class="combo-btn-arrow">{"\u{25E2}"}</span>
            </button>

            <PopupPanel
                is_open=is_open
                anchor=row_ref
                preferred_side=Side::Below
                preferred_align=Align::Start
                extra_style="min-width: 220px;"
            >
                <div class="layer-panel-title">"Band presets"</div>

                // ── All ──
                // Gives the recording's range: the rows below that are off
                // or cut compare their ranges with it, so they don't each
                // repeat the recording's highest frequency.
                <button
                    class=move || layer_opt_class(band_selected(state, 0.0, nyquist_for_current(state)), false)
                    on:click=move |_| {
                        let nyq = nyquist_for_current(state);
                        apply_band(state, 0.0, nyq);
                    }
                >{move || format!("All ({})", band::range_text(FocusRange::new(0.0, top_hz.get())))}</button>

                <SpeciesRows top_hz=top_hz/>

                // ── Selection / annotation / focus ──
                {move || {
                    let r = focused_range(state);
                    let (label, hint) = match (state.interaction.active_focus().get(), &r) {
                        (Some(ActiveFocus::TransientSelection), Some((lo, hi))) => (
                            "Selection".to_string(),
                            format!(" ({:.0}\u{2013}{:.0} kHz)", lo / 1000.0, hi / 1000.0),
                        ),
                        (Some(ActiveFocus::Annotations), Some((lo, hi))) => (
                            "Annotation".to_string(),
                            format!(" ({:.0}\u{2013}{:.0} kHz)", lo / 1000.0, hi / 1000.0),
                        ),
                        (Some(ActiveFocus::FrequencyFocus), Some((lo, hi))) => (
                            "Focus".to_string(),
                            format!(" ({:.0}\u{2013}{:.0} kHz)", lo / 1000.0, hi / 1000.0),
                        ),
                        _ => ("Selection / annotation".to_string(), String::new()),
                    };
                    let disabled = r.is_none();
                    let sel_range = r;
                    view! {
                        <button
                            class=move || layer_opt_class(
                                sel_range.is_some_and(|(lo, hi)| band_selected(state, lo, hi)),
                                disabled,
                            )
                            disabled=disabled
                            on:click=move |_| {
                                if let Some((lo, hi)) = focused_range(state) {
                                    apply_band(state, lo, hi);
                                }
                            }
                        >{label}{hint}</button>
                    }
                }}

                // ── Bat calls: lowest bat frequency (Settings > Bats) to Nyquist ──
                // Off, and says why, by the species rows' rule: on a 16 kHz
                // file the lowest bat frequency is above the file, and on a
                // 33 kHz file only 500 Hz of the range is left.
                {move || {
                    let nyquist = top_hz.get();
                    let range = FocusRange::lowest_bat_band(state.lowest_bat_hz() as f64);
                    let band = range.usable_in(nyquist);
                    let disabled = band.is_none();
                    let note = band::unusable_note(range, nyquist);
                    let has_note = note.is_some();
                    view! {
                        <button
                            class=move || {
                                let class = layer_opt_class(
                                    band.is_some_and(|b| band_selected(state, b.lo, b.hi)),
                                    disabled,
                                );
                                if has_note { format!("{class} has-note") } else { class.to_string() }
                            }
                            disabled=disabled
                            on:click=move |_| {
                                let nyquist = nyquist_for_current(state);
                                let range =
                                    FocusRange::lowest_bat_band(state.lowest_bat_hz_untracked() as f64);
                                if let Some(b) = range.usable_in(nyquist) {
                                    apply_band(state, b.lo, b.hi);
                                }
                            }
                        >
                            // Exact to the Hz: with whole kHz, a lowest bat
                            // frequency of 16.5 kHz read as 16 kHz, and a
                            // 33 kHz file's note said 16.5 kHz was too little.
                            <span class="preset-main">
                                {format!(
                                    "From lowest bat frequency (\u{2265}{} kHz)",
                                    crate::format_units::khz_value(range.lo.round() as i64, 3)
                                )}
                            </span>
                            {note.map(|n| view! { <span class="preset-note">{n}</span> })}
                        </button>
                    }
                }}

                // ── Audible ──
                <button
                    class=move || layer_opt_class(band_selected(state, 0.0, crate::dsp::ultrasonic::HEARING_LIMIT_HZ), false)
                    on:click=move |_| { apply_band(state, 0.0, crate::dsp::ultrasonic::HEARING_LIMIT_HZ); }
                >"Audible (\u{2264}20 kHz)"</button>

                <hr/>

                // ── None ──
                <button
                    class=move || layer_opt_class(!state.viewmode.hfr_enabled().get(), false)
                    on:click=move |_| { clear_band(state); }
                >"None"</button>

                <hr/>
                // Dimmed like other unavailable menu items while the mic is
                // live (the tutorial ends on pressing Play).
                <button
                    class=move || if crate::components::hfr_tour::tour_available(state) {
                        "layer-panel-opt"
                    } else {
                        "layer-panel-opt disabled"
                    }
                    disabled=move || !crate::components::hfr_tour::tour_available(state)
                    on:click=move |_| crate::components::hfr_tour::start_tour(state)
                >{crate::components::hfr_tour::TOUR_NAME}</button>
            </PopupPanel>
        </div>
    }
}
