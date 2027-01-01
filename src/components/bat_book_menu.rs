//! The View bar's Bat book control and its species menu.
//!
//!   ┌───────────────────────┐
//!   │ Bat book          ◖●  │  switch: shows or hides the drawn calls (B)
//!   ├───────────────────────┤
//!   │ ! Greater Mouse-ea… ▾ │  the chosen species; opens the species menu
//!   └───────────────────────┘
//!
//! The menu has a search box over every species in the bat book at the top.
//! Under it are the species in this audio (from its metadata, and from
//! classifier scans of it), the region's common bats (all of the region's
//! bats where the data doesn't mark which are common) and the species the
//! user picked from the search ("Chosen species"); while the box has text,
//! the species that match it instead. The region row is at the bottom, and
//! the region choices are a second view inside the same menu.
//!
//! Also here: `BatBookEffects`, which picks the region from the open
//! recording and selects the recording's species once per file.

use crate::bat_book::auto_resolve;
use crate::bat_book::data::{all_species, get_manifest};
use crate::bat_book::types::{BatBookEntry, BatBookMode, BatBookRegion, Commonness};
use crate::call_figures::link::{self, Names};
use crate::classifier::method_info::MethodFacts;
use crate::components::icons::Icon;
use crate::components::layer_panel::toggle_panel;
use crate::components::species_panel::{entry_for, open_species_text, shown_id};
use crate::components::switch_button::SwitchButton;
use crate::state::store_fields::*;
use crate::state::{AppState, LayerPanel};
use leptos::prelude::*;

/// Persist bat book mode to localStorage.
fn persist_mode(mode: &BatBookMode) {
    crate::settings::set_raw(crate::settings::keys::BAT_BOOK_MODE, mode.storage_key());
}

/// Persist favourites to localStorage.
fn persist_favourites(favs: &[BatBookRegion]) {
    let val: String = favs
        .iter()
        .map(|r| r.storage_key())
        .collect::<Vec<_>>()
        .join(",");
    crate::settings::set_raw(crate::settings::keys::BAT_BOOK_FAVOURITES, &val);
}

/// Persist the "Chosen species" list to localStorage.
fn persist_chosen(ids: &[String]) {
    crate::settings::set_raw(crate::settings::keys::BAT_BOOK_CHOSEN, &ids.join(","));
}

/// The region's name in the menu. Global's own label, "Global (All
/// Families)", doesn't fit "Region: …" and the headings.
pub(crate) fn region_name(r: BatBookRegion) -> &'static str {
    match r {
        BatBookRegion::Global => "Global",
        r => r.label(),
    }
}

/// The bat book's region with how it was chosen, and where the recording's
/// place is from when the region is that place's. Tracked.
pub(crate) fn region_text(state: AppState) -> (String, Option<String>) {
    let region = state.bat_book.region().get();
    let resolved = state.bat_book.auto_resolved().get();
    let place = resolved.and_then(|r| r.recording_place);
    let name = region_name(region);
    let text = match (&place, state.bat_book.mode().get()) {
        (Some(_), _) => format!("Region: {name} (from the recording)"),
        (None, BatBookMode::Auto) => format!("Region: {name} (Auto)"),
        (None, BatBookMode::Manual(_)) => format!("Region: {name}"),
    };
    (text, place.map(|p| p.detail(region.label())))
}

/// Picks the bat book region from the open recording, and selects the
/// recording's species once per file while the Bat book is on. Always
/// mounted (in `App`), so the region is known before the menu opens.
#[component]
pub fn BatBookEffects() -> impl IntoView {
    let state = expect_context::<AppState>();

    // Watches mode, files, and current_file_index. Sets bat_book_region
    // and bat_book_auto_resolved.
    // A recording with its own place (GPS or Xeno-Canto country) always uses
    // that place's region; a region picked in the menu is for recordings
    // without one. The exception is a picked region that is part of the
    // recording's region (VIC within Australia), which is kept.
    // Writes only on a change: the file list changes often (loading, tiles,
    // annotations), and every write wakes the menu, the species panel and
    // the auto-select below.
    Effect::new(move |_| {
        let mode = state.bat_book.mode().get();
        let idx = state.library.current_index().get();
        let favourites = state.bat_book.favourites().get_untracked();
        let resolved = state.library.files().with(|files| {
            let file = idx.and_then(|i| files.get(i));
            match mode {
                BatBookMode::Auto => Some(auto_resolve::resolve_auto(file, &favourites)),
                BatBookMode::Manual(picked) => file
                    .and_then(|f| auto_resolve::recording_region(f, &favourites))
                    .filter(|r| !picked.is_part_of(r.region)),
            }
        });
        let region = match (&resolved, mode) {
            (Some(r), _) => r.region,
            (None, BatBookMode::Manual(region)) => region,
            (None, BatBookMode::Auto) => BatBookRegion::Global,
        };
        if state.bat_book.region().get_untracked() != region {
            state.bat_book.region().set(region);
        }
        if state
            .bat_book
            .auto_resolved()
            .with_untracked(|r| *r != resolved)
        {
            state.bat_book.auto_resolved().set(resolved);
        }
    });

    // Select the recording's species once per file, while the Bat book is
    // on. Tracks (file id, species_id) so it happens once per file, as
    // `picked_for_file` does: a file's index changes when an earlier file is
    // closed.
    let auto_selected_for: RwSignal<Option<(u64, String)>> = RwSignal::new(None);
    Effect::new(move |_| {
        let is_open = state.bat_book.open().get();
        let resolved = state.bat_book.auto_resolved().get();
        let file_id = state.current_file_id_tracked();

        let Some(id) = file_id else { return };
        let Some(ref res) = resolved else { return };
        let Some(ref species_id) = res.matched_species_id else {
            return;
        };
        // `auto_resolved` is set only in Auto mode or when the region comes
        // from the recording's place.
        if !is_open || state.bat_book.picked_for_file().get_untracked() == Some(id) {
            return;
        }
        if auto_selected_for.get_untracked() == Some((id, species_id.clone())) {
            return;
        }
        auto_selected_for.set(Some((id, species_id.clone())));

        state.bat_book.selected_ids().set(vec![species_id.clone()]);
        state
            .bat_book
            .last_clicked_id()
            .set(Some(species_id.clone()));
        state.bat_book.ref_open().set(true);
        if state.bat_book.auto_focus().get_untracked() {
            apply_bat_book_ff(&state);
        }
    });
}

/// Choose species `id` from the menu. Without `add`: it becomes the one
/// species shown and the Bat book is turned on (a species already the only
/// one chosen opens its text instead). With `add` (Ctrl or Cmd): it is added
/// to or removed from the species chosen. Returns whether the menu should
/// close.
fn choose_species(state: AppState, id: &str, add: bool) -> bool {
    let ids = state.bat_book.selected_ids().get_untracked();
    let was_selected = ids.iter().any(|i| i == id);
    state
        .bat_book
        .picked_for_file()
        .set(state.current_file_id());
    if add {
        if was_selected {
            state
                .bat_book
                .selected_ids()
                .update(|ids| ids.retain(|i| i != id));
        } else {
            state
                .bat_book
                .selected_ids()
                .update(|ids| ids.push(id.to_string()));
            state.bat_book.shown_id().set(Some(id.to_string()));
            link::chosen_in_book(state, id);
        }
        state.bat_book.last_clicked_id().set(Some(id.to_string()));
        if state
            .bat_book
            .selected_ids()
            .with_untracked(|ids| ids.is_empty())
        {
            state.bat_book.ref_open().set(false);
            state.pop_bat_book_ff();
        } else {
            state.bat_book.ref_open().set(true);
            state.bat_book.open().set(true);
            if state.bat_book.auto_focus().get_untracked() {
                apply_bat_book_ff(&state);
            }
        }
        return false;
    }
    if was_selected && ids.len() == 1 {
        open_species_text(state);
        return true;
    }
    state.bat_book.selected_ids().set(vec![id.to_string()]);
    state.bat_book.shown_id().set(None);
    state.bat_book.last_clicked_id().set(Some(id.to_string()));
    state.bat_book.ref_open().set(true);
    state.bat_book.open().set(true);
    link::chosen_in_book(state, id);
    if state.bat_book.auto_focus().get_untracked() {
        apply_bat_book_ff(&state);
    }
    if state.library.current_index().get_untracked().is_none() {
        // No recording, so no drawn calls: show the text.
        open_species_text(state);
    }
    true
}

/// The Calls tab compares its calls with species `id` now: it becomes the
/// shown one, without turning the Bat book on. `band`: when the Bat book is on,
/// the HFR band follows too.
pub(crate) fn follow_calls(state: AppState, id: &str, band: bool) {
    let book = state.bat_book;
    book.picked_for_file().set(state.current_file_id());
    let is_listed = book
        .selected_ids()
        .with_untracked(|ids| ids.iter().any(|i| i == id));
    if !is_listed {
        book.selected_ids().set(vec![id.to_string()]);
    }
    book.shown_id().set(Some(id.to_string()));
    book.last_clicked_id().set(Some(id.to_string()));
    book.ref_open().set(true);
    if band && book.open().get_untracked() && book.auto_focus().get_untracked() {
        apply_bat_book_ff(&state);
    }
}

/// "35–80 kHz FM", or "no echolocation".
fn freq_note(lo_hz: f64, hi_hz: f64, call_type: &str, echolocates: bool) -> String {
    if !echolocates || (lo_hz == 0.0 && hi_hz == 0.0) {
        return "no echolocation".to_string();
    }
    let range = format!(
        "{}\u{2013}{} kHz",
        crate::bat_book::types::fmt_khz(lo_hz),
        crate::bat_book::types::fmt_khz(hi_hz)
    );
    if call_type.is_empty() {
        range
    } else {
        format!("{range} {call_type}")
    }
}

fn entry_note(e: &BatBookEntry) -> String {
    freq_note(e.freq_lo_hz, e.freq_hi_hz, e.call_type, e.echolocates)
}

/// The species named in the open recording's metadata, as bat book ids.
fn metadata_species(state: AppState) -> Option<String> {
    let idx = state.library.current_index().get()?;
    let region = state.bat_book.region().get();
    state.library.files().with(|files| {
        let file = files.get(idx)?;
        let sci = auto_resolve::get_scientific_name(file)?;
        auto_resolve::find_species(&sci, Some(region)).map(|s| s.id.clone())
    })
}

/// Species found in the open recording by any classifier scan, at or above
/// that scan's minimum confidence, as bat book ids with the classifiers'
/// names, most time first per scan. Classes match bat book species by
/// scientific name, the lookup the recording's metadata goes through.
pub(crate) fn detected_species(state: AppState) -> Vec<(String, Vec<&'static str>)> {
    use crate::classifier::summary::summarise;
    let Some(file_id) = state.current_file_id_tracked() else {
        return Vec::new();
    };
    let region = state.bat_book.region().get();
    let mut ids: Vec<(String, Vec<&'static str>)> = Vec::new();
    state.classifier.results().with(|results| {
        for ((measured, method), run) in results {
            if measured.file != file_id {
                continue;
            }
            let min = crate::classifier::min_confidence(state, *method);
            for row in summarise(run, min).species {
                let Some(label) = run.labels.get(row.class as usize) else {
                    continue;
                };
                if !label.is_species || label.is_sound {
                    continue;
                }
                if let Some(s) = auto_resolve::find_species(&label.scientific, Some(region)) {
                    let by = method.info().name;
                    match ids.iter_mut().find(|(id, _)| *id == s.id) {
                        Some((_, all)) if all.contains(&by) => {}
                        Some((_, all)) => all.push(by),
                        None => ids.push((s.id.clone(), vec![by])),
                    }
                }
            }
        }
    });
    ids
}

/// Show or hide the Bat book's drawn calls: the Bat book control's switch and
/// its row in the Layers menu. Turning it on with no species chosen, and
/// none in the recording's metadata for `BatBookEffects` to choose, opens the
/// species menu: there is nothing to draw yet.
pub fn set_open(state: AppState, now: bool) {
    state.bat_book.open().set(now);
    let file = state.current_file_id();
    let from_recording = file.is_some()
        && state.bat_book.picked_for_file().get_untracked() != file
        && state
            .bat_book
            .auto_resolved()
            .with_untracked(|r| r.as_ref().is_some_and(|r| r.matched_species_id.is_some()));
    if now
        && !from_recording
        && state
            .bat_book
            .selected_ids()
            .with_untracked(|ids| ids.is_empty())
    {
        state
            .panels
            .layer_panel_open()
            .set(Some(LayerPanel::BatBook));
    }
}

/// The name of the species whose calls are drawn, or "Choose species".
/// Reactive.
pub fn value_text(state: AppState) -> String {
    shown_id(state)
        .and_then(|id| entry_for(state, &id))
        .map(|e| e.name.to_string())
        .unwrap_or_else(|| "Choose species".to_string())
}

/// The View bar's Bat book control: the switch shows or hides the drawn
/// calls, the value line names the chosen species and opens the menu.
#[component]
pub fn BatBookButton() -> impl IntoView {
    let state = expect_context::<AppState>();
    let is_open =
        Signal::derive(move || state.panels.layer_panel_open().get() == Some(LayerPanel::BatBook));
    let on = Signal::derive(move || state.bat_book.open().get());
    let toggle = Callback::new(move |()| set_open(state, !state.bat_book.open().get_untracked()));
    // "Choose species" doesn't fit the 82 px control; the caret and the
    // tooltip say the rest.
    let value = Signal::derive(move || {
        shown_id(state)
            .and_then(|id| entry_for(state, &id))
            .map(|e| e.name.to_string())
            .unwrap_or_else(|| "Species".to_string())
    });
    let toggle_menu = Callback::new(move |()| toggle_panel(&state, LayerPanel::BatBook));
    // Only while the calls are shown: the warning is about the drawing.
    let alert = Signal::derive(move || {
        if state.bat_book.open().get() {
            state.bat_book.panel_warning().get()
        } else {
            None
        }
    });

    view! {
        <SwitchButton
            name="Bat book"
            class="bat-book-switch"
            on=on
            toggle=toggle
            value=value
            is_open=is_open
            toggle_menu=toggle_menu
            alert=alert
            // As narrow as "Bat book" and its switch allow. 82 px, with the
            // 32 px Overlays control beside it, keeps the View and Hear bars
            // on one line at 1440 px with the Files sidebar open
            // (e2e/view_3d.spec.ts; 84 px fits with nothing to spare). Species
            // names end in an ellipsis; the full name is on the lane.
            width="82px"
            switch_title="Show or hide the typical calls of the chosen species (B)"
            menu_title="Choose species or region"
            // The full name on the first line: the control cuts long names.
            value_title=Signal::derive(move || {
                let name = value_text(state);
                if shown_id(state).is_some() {
                    format!("{name}\nChoose species or region")
                } else {
                    "Choose species or region".to_string()
                }
            })
            // A column that doesn't scroll as a whole: the lists scroll
            // between the search box and the region row (.bb-lists).
            panel_style="width: min(320px, calc(100vw - 16px)); display: flex; flex-direction: column; overflow: hidden;"
        >
            <SpeciesMenu/>
        </SwitchButton>
    }
}

/// Which part of the species menu is showing.
#[derive(Clone, Copy, Debug, PartialEq)]
enum MenuView {
    Main,
    Region,
}

/// One species in the menu: common name over scientific name, a muted note
/// at the right, and with `remove` a button that takes it off the list.
fn species_row(
    state: AppState,
    id: String,
    name: String,
    sci: String,
    note: String,
    pick: Callback<(String, bool)>,
    remove: Option<(String, Callback<()>)>,
) -> impl IntoView {
    let sel_id = id.clone();
    let selected = move || {
        state
            .bat_book
            .selected_ids()
            .with(|ids| ids.contains(&sel_id))
    };
    let row = view! {
        <button
            class="bb-row"
            class:sel=selected
            on:click=move |ev: web_sys::MouseEvent| {
                pick.run((id.clone(), ev.ctrl_key() || ev.meta_key()));
            }
        >
            <span class="bb-row-names">
                <span class="bb-row-name">{name}</span>
                {(!sci.is_empty()).then(|| view! { <span class="bb-row-sci"><i>{sci}</i></span> })}
            </span>
            <span class="bb-row-note">{note}</span>
        </button>
    };
    match remove {
        Some((title, remove)) => view! {
            <div class="bb-row-wrap">
                {row}
                <button
                    class="bb-row-remove"
                    title=title.clone()
                    aria-label=title
                    on:click=move |_| remove.run(())
                >"\u{00d7}"</button>
            </div>
        }
        .into_any(),
        None => row.into_any(),
    }
}

/// A row of the menu for the bat book entry `e`.
fn entry_row(
    state: AppState,
    e: &BatBookEntry,
    note: String,
    pick: Callback<(String, bool)>,
) -> impl IntoView {
    species_row(
        state,
        e.id.to_string(),
        e.name.to_string(),
        e.scientific_name.to_string(),
        note,
        pick,
        None,
    )
}

#[component]
fn SpeciesMenu() -> impl IntoView {
    let state = expect_context::<AppState>();
    let menu_view = RwSignal::new(MenuView::Main);
    let pick = Callback::new(move |(id, add): (String, bool)| {
        if choose_species(state, &id, add) {
            state.panels.layer_panel_open().set(None);
        }
    });

    move || {
        match menu_view.get() {
        MenuView::Main => view! { <MainList menu_view=menu_view pick=pick/> }.into_any(),
        MenuView::Region => view! {
            <div class="bb-menu">
                <div class="bb-menu-nav">
                    <button class="bb-back" on:click=move |_| menu_view.set(MenuView::Main)>"\u{2039} Back"</button>
                    <span class="bb-menu-title">"Region"</span>
                </div>
                <div class="bb-lists">
                    <RegionMenu done=Callback::new(move |()| menu_view.set(MenuView::Main))/>
                </div>
            </div>
        }
        .into_any(),
    }
    }
}

/// Moves the keyboard focus to the search box or the species row before
/// (`down` false) or after the one that has it, inside `frame`. Returns
/// false when there is nowhere to move to.
fn move_focus(frame: &web_sys::HtmlElement, down: bool) -> bool {
    use wasm_bindgen::JsCast;
    let Ok(list) = frame.query_selector_all("input.bb-search, button.bb-row") else {
        return false;
    };
    let items: Vec<web_sys::HtmlElement> = (0..list.length())
        .filter_map(|i| list.item(i)?.dyn_into().ok())
        .collect();
    let active = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.active_element());
    let pos = items.iter().position(|e| {
        active
            .as_ref()
            .is_some_and(|a| a == AsRef::<web_sys::Element>::as_ref(e))
    });
    let next = match (down, pos) {
        (true, None) => 0,
        (true, Some(p)) if p + 1 < items.len() => p + 1,
        (false, Some(p)) if p > 0 => p - 1,
        _ => return false,
    };
    items.get(next).is_some_and(|e| e.focus().is_ok())
}

/// Every species in the bat book whose common, scientific or older
/// scientific name contains `query`, by common name.
fn search_matches(query: &str) -> Vec<&'static crate::bat_book::types::BatSpecies> {
    let q = query.trim().to_lowercase();
    let mut matches: Vec<_> = all_species()
        .iter()
        .filter(|s| {
            s.name.to_lowercase().contains(&q)
                || s.scientific_name.to_lowercase().contains(&q)
                || s.synonyms.iter().any(|n| n.to_lowercase().contains(&q))
        })
        .collect();
    matches.sort_by(|a, b| a.name.cmp(&b.name));
    matches
}

/// The species menu: a search box over every species in the bat book, then
/// the lists (or, while there is text in the box, the species that match
/// it), then the region row. The lists scroll between the box and the
/// region row.
#[component]
fn MainList(menu_view: RwSignal<MenuView>, pick: Callback<(String, bool)>) -> impl IntoView {
    let state = expect_context::<AppState>();
    let query = RwSignal::new(String::new());
    let searching = Memo::new(move |_| query.with(|q| !q.trim().is_empty()));
    let input_ref = NodeRef::<leptos::html::Input>::new();
    let frame_ref = NodeRef::<leptos::html::Div>::new();

    // The search box takes the focus on desktop, so typing searches. Not on
    // a touch device: the on-screen keyboard would cover the menu. The menu
    // is hidden for its first frame or two while it is placed, and a hidden
    // box can't take the focus, so this tries once a frame until it does.
    if !crate::web_util::touch_device(state) {
        fn try_focus(input: NodeRef<leptos::html::Input>, frames_left: u32) {
            let Some(Some(el)) = input.try_get_untracked() else {
                return;
            };
            let _ = el.focus();
            let focused = web_sys::window()
                .and_then(|w| w.document())
                .and_then(|d| d.active_element())
                .is_some_and(|a| a == *AsRef::<web_sys::Element>::as_ref(&el));
            if !focused && frames_left > 0 {
                request_animation_frame(move || try_focus(input, frames_left - 1));
            }
        }
        request_animation_frame(move || try_focus(input_ref, 10));
    }

    // A species picked from the search is also added to "Chosen species".
    let pick_and_keep = Callback::new(move |(id, add): (String, bool)| {
        state.bat_book.chosen_ids().update(|ids| {
            if !ids.contains(&id) {
                ids.push(id.clone());
            }
        });
        persist_chosen(&state.bat_book.chosen_ids().get_untracked());
        pick.run((id, add));
    });

    let matches_view = move || {
        let q = query.get();
        let matches = search_matches(&q);
        if matches.is_empty() {
            return view! {
                <div class="bb-empty">{format!("No species match \u{201c}{}\u{201d}", q.trim())}</div>
            }
            .into_any();
        }
        matches
            .into_iter()
            .map(|s| {
                species_row(
                    state,
                    s.id.clone(),
                    s.name.clone(),
                    s.scientific_name.clone(),
                    freq_note(s.freq_lo_hz, s.freq_hi_hz, &s.call_type, s.echolocates),
                    pick_and_keep,
                    None,
                )
            })
            .collect_view()
            .into_any()
    };

    let on_keydown = move |ev: web_sys::KeyboardEvent| {
        let key = ev.key();
        match key.as_str() {
            "ArrowDown" | "ArrowUp" => {
                let Some(frame) = frame_ref.get_untracked() else {
                    return;
                };
                // Stops the arrow keys scrolling the spectrogram too.
                ev.prevent_default();
                ev.stop_propagation();
                move_focus(&frame, key == "ArrowDown");
            }
            // The app's key handler skips text boxes, and here Escape first
            // clears the search: so the menu handles it.
            "Escape" => {
                ev.prevent_default();
                ev.stop_propagation();
                if searching.get_untracked() {
                    query.set(String::new());
                    if let Some(el) = input_ref.get_untracked() {
                        let _ = el.focus();
                    }
                } else {
                    state.panels.layer_panel_open().set(None);
                }
            }
            _ => {}
        }
    };
    // Enter in the search box picks the first match.
    let on_input_keydown = move |ev: web_sys::KeyboardEvent| {
        if ev.key() != "Enter" || !searching.get_untracked() {
            return;
        }
        ev.prevent_default();
        let first = search_matches(&query.get_untracked())
            .first()
            .map(|s| s.id.clone());
        if let Some(id) = first {
            pick_and_keep.run((id, ev.ctrl_key() || ev.meta_key()));
        }
    };

    // Species in this audio: from its metadata, then from classifier scans.
    let in_audio = Memo::new(move |_| {
        let named = Names::of(state);
        let found = detected_species(state).into_iter().map(|(id, _)| id);
        let mut rows: Vec<(String, String)> = Vec::new();
        for id in metadata_species(state).into_iter().chain(found) {
            if !rows.iter().any(|(r, _)| *r == id) {
                let note = named.known(&id, None).text();
                rows.push((id, note));
            }
        }
        rows
    });
    let audio_section = move || {
        let rows = in_audio.get();
        (!rows.is_empty()).then(|| {
            view! {
                <div class="bb-heading">"Species in this audio"</div>
                {rows.into_iter().filter_map(|(id, note)| {
                    let e = entry_for(state, &id)?;
                    Some(entry_row(state, &e, note, pick))
                }).collect_view()}
            }
        })
    };

    // The region's bats: the common ones first where the data marks them.
    let expanded = RwSignal::new(false);
    let region_section = move || {
        let region = state.bat_book.region().get();
        let m = get_manifest(region);
        let marked = m.entries.iter().any(|e| e.commonness.is_some());
        let is_common = |e: &BatBookEntry| {
            matches!(
                e.commonness,
                Some(Commonness::VeryCommon | Commonness::Common)
            )
        };
        let heading = if region == BatBookRegion::Global {
            "Bat families (Global)".to_string()
        } else if marked {
            format!("Common bats in {}", region_name(region))
        } else {
            format!("Bats in {}", region_name(region))
        };
        let (first, rest): (Vec<&BatBookEntry>, Vec<&BatBookEntry>) = if marked {
            m.entries.iter().partition(|e| is_common(e))
        } else {
            (m.entries.iter().collect(), Vec::new())
        };
        let total = m.entries.len();
        let row = |e: &BatBookEntry| entry_row(state, e, entry_note(e), pick);
        view! {
            <div class="bb-heading">{heading}</div>
            {first.into_iter().map(row).collect_view()}
            {(!rest.is_empty()).then(|| if expanded.get() {
                view! {
                    <div class="bb-divider"></div>
                    {rest.into_iter().map(row).collect_view()}
                }.into_any()
            } else {
                view! {
                    <button class="bb-row bb-more" on:click=move |_| expanded.set(true)>
                        {format!("All {total} species in {}", region_name(region))}
                    </button>
                }.into_any()
            })}
        }
    };

    // Species added from the search.
    let chosen_section = move || {
        let ids = state.bat_book.chosen_ids().get();
        (!ids.is_empty()).then(|| {
            view! {
                <div class="bb-heading">"Chosen species"</div>
                {ids.into_iter().filter_map(|id| {
                    let e = entry_for(state, &id)?;
                    let remove_id = id.clone();
                    let remove = Callback::new(move |()| {
                        state.bat_book.chosen_ids().update(|ids| ids.retain(|i| *i != remove_id));
                        persist_chosen(&state.bat_book.chosen_ids().get_untracked());
                    });
                    let title = format!("Remove {} from chosen species", e.name);
                    Some(species_row(
                        state,
                        e.id.to_string(),
                        e.name.to_string(),
                        e.scientific_name.to_string(),
                        entry_note(&e),
                        pick,
                        Some((title, remove)),
                    ))
                }).collect_view()}
            }
        })
    };

    let region_row = move || {
        let (text, tip) = region_text(state);
        view! {
            <button class="bb-row bb-action" title=tip on:click=move |_| menu_view.set(MenuView::Region)>
                <Icon kind=Icon::MapPin />
                <span>{text}</span>
            </button>
        }
    };

    view! {
        <div class="bb-menu" node_ref=frame_ref on:keydown=on_keydown>
            <input
                node_ref=input_ref
                class="bb-search"
                type="search"
                placeholder="Search all species in the Bat book"
                aria-label="Search all species in the Bat book by common or scientific name"
                prop:value=move || query.get()
                on:input=move |ev| query.set(event_target_value(&ev))
                on:keydown=on_input_keydown
            />
            <div class="bb-lists">
                <Show when=move || !searching.get() fallback=matches_view>
                    {audio_section}
                    {region_section}
                    {chosen_section}
                </Show>
            </div>
            <div class="bb-divider"></div>
            {region_row}
        </div>
    }
}

/// The region choices: Auto, favourites, all regions, and this device's
/// location. `done` is called after a choice.
#[component]
fn RegionMenu(done: Callback<()>) -> impl IntoView {
    let state = expect_context::<AppState>();

    let select_auto = move |ev: web_sys::MouseEvent| {
        ev.stop_propagation();
        state.bat_book.mode().set(BatBookMode::Auto);
        persist_mode(&BatBookMode::Auto);
        done.run(());
    };

    let is_auto_active = move || state.bat_book.mode().get() == BatBookMode::Auto;

    // The open recording's own place, which wins over the options below.
    let recording = move || {
        let resolved = state.bat_book.auto_resolved().get()?;
        let place = resolved.recording_place.clone()?;
        Some((resolved.region, place))
    };

    // "Set region from my location": None = idle, Some(None) = waiting,
    // Some(Some(msg)) = failed with msg.
    let locating: RwSignal<Option<Option<String>>> = RwSignal::new(None);
    let on_locate = move |ev: web_sys::MouseEvent| {
        ev.stop_propagation();
        if locating.get_untracked() == Some(None) {
            return;
        }
        locating.set(Some(None));
        leptos::task::spawn_local(async move {
            use crate::bat_book::auto_resolve::{region_at, PositionRegion};
            use crate::device_location::{ask, LocationError};
            // The position stays on the device: here it picks a region, and
            // it is kept in memory as the bird list's place for recordings
            // without one.
            let msg = match ask(state).await {
                Err(LocationError::Denied) => "Location permission denied".to_string(),
                Err(LocationError::Unavailable(m)) => format!("Location unavailable: {m}"),
                Ok((lat, lon)) => match region_at(lat as f32, lon as f32) {
                    PositionRegion::Found(r, _) => {
                        let mode = BatBookMode::Manual(r);
                        state.bat_book.mode().set(mode);
                        persist_mode(&mode);
                        locating.try_set(None);
                        done.run(());
                        return;
                    }
                    PositionRegion::NoCountry => {
                        "No country found for your location. Pick a region from the list."
                            .to_string()
                    }
                    PositionRegion::NoRegion(c) => {
                        format!("No Bat book region for {c}. Pick a region from the list.")
                    }
                },
            };
            locating.try_set(Some(Some(msg)));
            // The message is under the button at the end of a scrolling menu;
            // scroll it into view once it has been drawn.
            request_animation_frame(|| {
                if let Some(el) = web_sys::window()
                    .and_then(|w| w.document())
                    .and_then(|d| d.query_selector(".bat-book-region-error").ok().flatten())
                {
                    el.scroll_into_view_with_bool(false);
                }
            });
        });
    };

    view! {
        <div class="bat-book-region-menu">
            // ── The recording's own place ────────────
            {move || recording().map(|(region, place)| view! {
                <div class="bat-book-region-recording">
                    <div>{format!("This recording: {}", region.label())}</div>
                    <div class="bat-book-region-recording-src">{place.detail(region.label())}</div>
                </div>
                <div class="bat-book-region-separator"></div>
                <div class="bat-book-region-heading">"For recordings without location data"</div>
            })}

            // ── Auto option ──────────────────────────
            <button
                class=move || if is_auto_active() { "bat-book-region-opt active" } else { "bat-book-region-opt" }
                on:click=select_auto
            >
                <span class="bat-book-star active">{"\u{2605}"}</span>
                "Auto"
            </button>

            // ── Favourites section ───────────────────
            {move || {
                let favs = state.bat_book.favourites().get();
                if favs.is_empty() {
                    return Vec::new();
                }
                let mut items: Vec<leptos::tachys::view::any_view::AnyView> = Vec::new();
                items.push(view! { <div class="bat-book-region-separator"></div> }.into_any());
                for &r in &favs {
                    items.push(view! { <RegionOption region=r is_favourite=true done=done /> }.into_any());
                }
                items
            }}

            // ── Separator ────────────────────────────
            <div class="bat-book-region-separator"></div>

            // ── All regions ──────────────────────────
            {BatBookRegion::ALL.iter().map(|&r| {
                view! { <RegionOption region=r is_favourite=false done=done /> }
            }).collect_view()}

            // ── This device's location ───────────────
            <div class="bat-book-region-separator"></div>
            <button
                class="bat-book-region-opt bat-book-region-locate"
                title="Your location stays on this device and is not saved."
                disabled=move || locating.get() == Some(None)
                on:click=on_locate
            >
                <Icon kind=Icon::MapPin />
                {move || if locating.get() == Some(None) {
                    "Getting location\u{2026}"
                } else {
                    "Set region from my location"
                }}
            </button>
            {move || locating.get().flatten().map(|msg| view! {
                <div class="bat-book-region-error" role="alert">{msg}</div>
            })}
        </div>
    }
}

/// A single region option in the region choices, with star toggle and selection.
#[component]
fn RegionOption(
    region: BatBookRegion,
    /// If true, this is rendered in the favourites section (star already filled).
    is_favourite: bool,
    done: Callback<()>,
) -> impl IntoView {
    let state = expect_context::<AppState>();
    let r = region;

    let is_active = move || {
        match state.bat_book.mode().get() {
            BatBookMode::Manual(mr) => mr == r,
            BatBookMode::Auto => {
                // In auto mode, highlight the resolved region, unless it came
                // from the recording's place: these options are for
                // recordings without one.
                state
                    .bat_book
                    .auto_resolved()
                    .get()
                    .is_some_and(|res| res.region == r && res.recording_place.is_none())
            }
        }
    };

    let is_fav = move || {
        if is_favourite {
            true // already in fav section
        } else {
            state.bat_book.favourites().get().contains(&r)
        }
    };

    let on_star = move |ev: web_sys::MouseEvent| {
        ev.stop_propagation();
        state.bat_book.favourites().update(|favs| {
            if let Some(pos) = favs.iter().position(|&f| f == r) {
                favs.remove(pos);
            } else {
                favs.push(r);
            }
        });
        persist_favourites(&state.bat_book.favourites().get_untracked());
    };

    let on_select = move |ev: web_sys::MouseEvent| {
        ev.stop_propagation();
        let mode = BatBookMode::Manual(r);
        state.bat_book.mode().set(mode);
        persist_mode(&mode);
        done.run(());
    };

    view! {
        <button
            class=move || if is_active() { "bat-book-region-opt active" } else { "bat-book-region-opt" }
            on:click=on_select
        >
            <span
                class=move || if is_fav() { "bat-book-star active" } else { "bat-book-star" }
                on:click=on_star
            >
                {move || if is_fav() { "\u{2605}" } else { "\u{2606}" }}
            </span>
            {r.label()}
        </button>
    }
}

/// The combined frequency range of the chosen species, Hz, or None with
/// none chosen.
fn combined_band_ff_range(state: &AppState) -> Option<(f64, f64)> {
    let ids = state.bat_book.selected_ids().get_untracked();
    let mut lo = f64::MAX;
    let mut hi = f64::MIN;
    for id in &ids {
        if let Some(e) = untrack(|| entry_for(*state, id)) {
            lo = lo.min(e.freq_lo_hz);
            hi = hi.max(e.freq_hi_hz);
        }
    }
    (lo < hi).then_some((lo, hi))
}

/// Apply the combined BandFF range from selected bat book entries.
/// Shows toasts for out-of-range conditions.
/// Uses the focus stack to push/update the BatBook override layer.
fn apply_bat_book_ff(state: &AppState) {
    let Some((lo, hi)) = combined_band_ff_range(state) else {
        state.pop_bat_book_ff();
        return;
    };

    let files = state.library.files().get_untracked();
    let Some(idx) = state.library.current_index().get_untracked() else {
        return;
    };
    let Some(file) = files.get(idx) else { return };
    let nyquist = file.audio.sample_rate as f64 / 2.0;

    if lo >= nyquist {
        state.show_info_toast(format!(
            "Frequency range {}\u{2013}{} kHz is above this file's Nyquist ({} kHz)",
            (lo / 1000.0) as u32,
            (hi / 1000.0) as u32,
            (nyquist / 1000.0) as u32,
        ));
        return;
    }

    let clamped_hi = hi.min(nyquist);
    if clamped_hi < hi {
        state.show_info_toast(format!(
            "Frequency range clamped to {}\u{2013}{} kHz (file Nyquist: {} kHz)",
            (lo / 1000.0) as u32,
            (clamped_hi / 1000.0) as u32,
            (nyquist / 1000.0) as u32,
        ));
    }

    state.push_bat_book_ff(lo, clamped_hi);
}
