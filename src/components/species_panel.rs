//! Species panel: the chosen bat book species' typical calls, drawn at the
//! recording's own time scale (px per second) and frequency scale so call
//! lengths, spacing and frequencies can be compared directly, and the
//! species' text.
//!
//! - Desktop: the calls are drawn in a lane between the kHz scale and the
//!   spectrogram (`SpeciesLane`). The lane takes its width from the
//!   spectrogram, so it covers none of the recording. The species' name is
//!   written in the lane above or below the calls, never on them. Pressing
//!   the lane opens the text in the right sidebar's Bat book tab
//!   (`BatBookPanel`).
//! - Phones and small windows: no lane. The calls float over the
//!   spectrogram, see-through, and can be dragged sideways onto a real call
//!   (`SpeciesFloat`). The text is in the species card, a bottom sheet
//!   (`SpeciesInfoCard`).
//!
//! The text is one component (`SpeciesText`) in both places.
//!
//! The drawing uses a different colour scheme from the recording (greyscale,
//! or cividis when the recording itself is greyscale) so it is never read as
//! part of the recording. It redraws only on view-scale changes, never on
//! playback position.

use leptos::prelude::*;
use std::sync::Arc;
use wasm_bindgen::JsCast;

use crate::bat_book::auto_resolve;
use crate::bat_book::call_sketch::{
    self, CallSketch, Form, FormKind, Range, SketchCall, StripLayout, StripWidth, STRIP_PAD,
};
use crate::bat_book::data::get_manifest;
use crate::bat_book::types::BatBookEntry;
use crate::call_figures::link::{self, Names};
use crate::call_figures::{book, text, Pointed, PointedAt, ShownCall};
use crate::canvas::call_marks::{Measured, TYPICAL_COLOR};
use crate::canvas::spectrogram_renderer::{freq_to_y, Colormap};
use crate::classifier::strips::ordinal;
use crate::components::file_sidebar::call_figures_panel::{comparison, Point};
use crate::dsp::call_shape::CallFigures;
use crate::heard_axis::HeardAxis;
use crate::overlays::SettingsPlace;
use crate::state::store_fields::*;
use crate::state::{AppState, LayerPanel, RightSidebarTab, SpectSize};

/// Narrowest lane, CSS px: room for the 24 px close button with a gap either
/// side, for the name written vertically, and for one short call with
/// `STRIP_PAD` either side of it. The lane stays this wide until one call
/// needs more, so at most zoom levels the spectrogram's left edge stays put.
const LANE_MIN_W: f64 = 48.0;
/// Widest lane, as a fraction of the width the lane and the spectrogram
/// share: past this the lane takes too much of the recording's width.
const LANE_MAX_FRACTION: f64 = 0.25;
/// The lane's width is rounded up to a multiple of this, CSS px, so that
/// zooming changes the spectrogram's width in steps, not at every zoom step.
const LANE_STEP: f64 = 8.0;
/// A new lane width waits until the zoom has been still this long, ms. A
/// new width moves the spectrogram's left edge, and during a zoom gesture
/// that would move the point under the pointer.
const LANE_SETTLE_MS: f64 = 250.0;
/// Below this size (phones, small windows) there is no lane: the calls float
/// over the spectrogram and the text goes in the species card. The width is
/// the lane's and the spectrogram's together.
const LANE_MIN_VIEW_W: f64 = 540.0;
const LANE_MIN_VIEW_H: f64 = 230.0;
/// The floating drawing (no lane) is at least this wide, CSS px: one short
/// call and the padding either side of it.
const FLOAT_MIN_W: f64 = 36.0;
/// The floating drawing is at most this fraction of the spectrogram's width.
const FLOAT_MAX_FRACTION: f64 = 0.35;
/// Gap between the floating drawing and the right edge of the view where it
/// starts, CSS px.
const FLOAT_START_GAP: f64 = 8.0;
/// A press on the floating drawing that moves less than this is a tap (it
/// opens the species card), CSS px.
const TAP_SLOP: f64 = 6.0;
/// Clear space above and below the drawn calls, CSS px: the glow drawn
/// round the lines (6 px blur) and a little room.
const BAND_MARGIN: f64 = 12.0;
/// Room the close button needs at the top or bottom of the lane, CSS px: the
/// 24 px button (`.species-lane-close`, the smallest easy press target) and
/// a gap round it.
const CLOSE_ROOM: f64 = 30.0;
/// Room the floating drawing's close button needs above the drawing, CSS px:
/// the 32 px button (`.species-float-close`, pressed with a finger) and a gap.
const FLOAT_CLOSE_ROOM: f64 = 38.0;
/// The name in the lane: font, its line height and the gap kept from the
/// lane's edges and from the calls, CSS px.
const LABEL_FONT: &str = "11px sans-serif";
const LABEL_LINE: f64 = 14.0;
const LABEL_PAD: f64 = 4.0;
/// The card's drawing: height, the left margin for kHz labels, and the
/// bottom margin for the time scale, CSS px.
const CARD_SKETCH_H: f64 = 150.0;
const CARD_AXIS_W: f64 = 52.0;
const CARD_SCALE_H: f64 = 18.0;
/// The card stretches time so the calls fill its width, but keeps each call
/// at least this wide, CSS px, by drawing fewer calls of the train.
const CARD_MIN_CALL_PX: f64 = 10.0;

/// The main view's scale, which the drawing copies.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ViewScale {
    /// CSS px per second.
    px_per_s: f64,
    /// Visible frequency range, Hz.
    min_hz: f64,
    max_hz: f64,
    /// Highest frequency in the recording (half its sample rate), Hz.
    file_max_hz: f64,
    /// Spectrogram size, CSS px.
    css_w: f64,
    css_h: f64,
    /// Set when the axis gives heard values (XForm with TE or PS). Under PS
    /// the picture is of the shifted audio, and the calls are drawn shifted
    /// with it.
    heard: Option<HeardAxis>,
    /// Set while the spectrogram is in 3D.
    floor: Option<crate::view_3d::Floor>,
}

impl ViewScale {
    /// Where a frequency of the recording is in the picture, Hz.
    fn picture_hz(&self, khz: f64) -> f64 {
        let hz = khz * 1000.0;
        self.heard.map_or(hz, |h| h.picture_hz(hz))
    }

    /// The y position of a frequency of the recording, CSS px.
    fn y_of(&self, khz: f64) -> f64 {
        let y = freq_to_y(self.picture_hz(khz), self.min_hz, self.max_hz, self.css_h);
        self.floor.map_or(y, |f| f.project_y(y))
    }
}

/// Where the drawn calls are when none of them is in the visible frequency
/// range.
#[derive(Clone, Copy, Debug, PartialEq)]
enum OutOfView {
    /// Above the view; zooming out on frequency shows them.
    Above,
    /// Above the recording's highest frequency: the recording can't show them.
    AboveRecording {
        lo_khz: f64,
        hi_khz: f64,
        top_khz: f64,
    },
    /// Below the view; zooming out on frequency shows them.
    Below,
}

/// The species the panel shows: its bat book entry and its sketch, if any.
#[derive(Clone, Debug, PartialEq)]
struct Shown {
    entry: BatBookEntry,
    sketch: Option<&'static CallSketch>,
}

/// The id of the species the panel shows: the chosen one of several
/// selected, else the last selected.
pub fn shown_id(state: AppState) -> Option<String> {
    let ids = state.bat_book.selected_ids().get();
    let chosen = state.bat_book.shown_id().get();
    match chosen {
        Some(id) if ids.contains(&id) => Some(id),
        _ => ids.last().cloned(),
    }
}

/// The drawn calls are shown (the lane or the floating drawing): the Bat
/// book switch is on, a species is chosen, and clean view is off.
fn panel_open(state: AppState) -> bool {
    state.bat_book.open().get()
        && state.bat_book.ref_open().get()
        && !state.viewmode.clean_view().get()
}

/// The spectrogram is too small for a lane (phones, small windows).
fn small_view(state: AppState) -> bool {
    let v = state.bat_book.spect_size().get();
    v.w > 0.0 && (v.w < LANE_MIN_VIEW_W || v.h < LANE_MIN_VIEW_H)
}

/// The drawn calls float over the spectrogram instead of having a lane.
pub fn text_below(state: AppState) -> bool {
    panel_open(state) && small_view(state)
}

/// The species text goes in the species card (a bottom sheet) rather than
/// the right sidebar's Bat book tab: on phones and in small windows.
pub fn text_in_card(state: AppState) -> bool {
    state.status.is_mobile().get() || small_view(state)
}

/// Shows the chosen species' text: the species card on phones and in small
/// windows, else the right sidebar on its Bat book tab.
pub fn open_species_text(state: AppState) {
    let card = untrack(|| text_in_card(state));
    if card {
        // On a phone the sidebar would cover the card.
        if state.status.is_mobile().get_untracked() {
            state.panels.right_collapsed().set(true);
        }
        state.bat_book.info_open().set(true);
    } else {
        state.panels.right_collapsed().set(false);
        state.panels.right_tab().set(RightSidebarTab::BatBook);
    }
}

pub(crate) fn entry_for(state: AppState, id: &str) -> Option<BatBookEntry> {
    let region = state.bat_book.region().get();
    get_manifest(region)
        .entries
        .into_iter()
        .find(|e| e.id == id)
        .or_else(|| auto_resolve::find_entry_any_book(id))
}

/// The form chosen in the panel, or search calls when the species lacks it.
fn chosen_form(sketch: &'static CallSketch, state: AppState) -> Form<'static> {
    state
        .bat_book
        .call_form()
        .with(|key| sketch.form(key))
        .unwrap_or_else(|| sketch.search())
}

/// The name of the species chosen in the Bat book and the call drawn for it,
/// or `None` when no call is drawn: the Bat book is off, no species is
/// chosen, or it has no drawing.
pub(crate) fn drawn_form(state: AppState) -> Option<(String, Form<'static>)> {
    if !(state.bat_book.open().get() && state.bat_book.ref_open().get()) {
        return None;
    }
    let id = shown_id(state)?;
    let form = chosen_form(call_sketch::for_species(&id)?, state);
    form.drawable()
        .then(|| entry_for(state, &id))?
        .map(|e| (e.name.to_string(), form))
}

/// Lowest and highest frequency drawn, kHz: the calls and their harmonics.
pub(crate) fn drawn_khz_extent(form: Form<'static>) -> Option<(f64, f64)> {
    let (lo, hi) = form.khz_extent()?;
    let multiples = || {
        form.sequence()
            .into_iter()
            .flat_map(|c| c.harmonics.iter().map(|h| h.multiple))
    };
    Some((
        lo * multiples().fold(1.0, f64::min),
        hi * multiples().fold(1.0, f64::max),
    ))
}

/// Colour scheme for the drawing: one the recording isn't using.
pub(crate) fn sketch_colormap(state: AppState) -> Colormap {
    let main = state.spect.colormap_preference().get();
    let hfr = state.spect.hfr_colormap_preference().get();
    if main == Colormap::Greyscale || hfr == Colormap::Greyscale {
        Colormap::Cividis
    } else {
        Colormap::Greyscale
    }
}

fn rgba(c: [u8; 3], a: f64) -> String {
    format!("rgba({},{},{},{a:.3})", c[0], c[1], c[2])
}

fn fmt(v: f64) -> String {
    if (v - v.round()).abs() < 0.05 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.1}")
    }
}

fn range_text(r: Option<&Range>, unit: &str) -> Option<String> {
    let r = r?;
    let v = r.value()?;
    let typical = format!("{} {unit}", fmt(v));
    match (r.min, r.max) {
        (Some(a), Some(b)) if a < b => Some(format!("{typical} ({} to {} {unit})", fmt(a), fmt(b))),
        _ => Some(typical),
    }
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// "300 ms" under a second, "1.2 s" from a second up.
fn duration_text(s: f64) -> String {
    if s < 1.0 {
        format!("{} ms", fmt(s * 1000.0))
    } else {
        format!("{} s", fmt(s))
    }
}

/// The facts of one form, one line each, in the order a reader compares
/// them with the recording: frequency, call length, spacing. `in_table`: those
/// that the table beside the open call has are left out. `is_constant`: of a bat
/// that holds one frequency, whose sweeps are only at the ends of a call.
fn form_facts(form: Form<'static>, in_table: bool, is_constant: bool) -> Vec<String> {
    let one = |field: &str| {
        if form.is_one_source(field) {
            ", 1 source"
        } else {
            ""
        }
    };
    // Each kind of call once, in train order: two for a species that
    // alternates high and low calls, first and last for an approach.
    let mut kinds: Vec<&SketchCall> = Vec::new();
    for c in form.sequence().into_iter().chain(form.calls.iter()) {
        if !kinds.iter().any(|k| k.name == c.name) {
            kinds.push(c);
        }
    }
    if form.kind == FormKind::Search || form.is_ramp() {
        // Search lists only the calls of its train; an approach its two ends.
        let seq = form.sequence();
        kinds.retain(|k| seq.iter().any(|c| c.name == k.name));
    }
    let several = kinds.len() > 1;
    let prefix = |c: &SketchCall| {
        if several && c.name.contains(' ') {
            // A name that says what it is: "First element".
            format!("{}: ", capitalize(&c.name))
        } else if several {
            format!("{} call: ", capitalize(&c.name))
        } else {
            String::new()
        }
    };
    let mut facts = Vec::new();
    for c in &kinds {
        let freq = range_text(c.peak_khz.as_ref(), "kHz")
            .map(|t| ("Peak frequency", "peak_khz", t))
            .or_else(|| {
                range_text(c.characteristic_khz.as_ref(), "kHz")
                    .map(|t| ("Characteristic frequency", "characteristic_khz", t))
            });
        let sweep = match (
            c.start_khz.as_ref().and_then(Range::value),
            c.end_khz.as_ref().and_then(Range::value),
        ) {
            (Some(a), Some(b)) => Some(format!("from {} to {} kHz", fmt(a), fmt(b))),
            _ => None,
        };
        match (freq, sweep) {
            (Some((label, field, t)), _) => {
                let label = if several {
                    label.to_lowercase()
                } else {
                    label.to_string()
                };
                facts.push(format!("{}{label} {t}{}", prefix(c), one(field)));
            }
            (None, Some(sw)) => {
                let label = if several { "sweeps" } else { "Sweeps" };
                facts.push(format!("{}{label} {sw}{}", prefix(c), one("start_khz")));
            }
            _ => {}
        }
    }
    let lengths: Vec<Option<String>> = kinds
        .iter()
        .map(|c| range_text(c.duration_ms.as_ref(), "ms"))
        .collect();
    if form.is_ramp() && kinds.len() == 2 {
        let v = |c: &SketchCall| c.duration_ms.as_ref().and_then(Range::value);
        if let (Some(a), Some(b)) = (v(kinds[0]), v(kinds[1])) {
            facts.push(format!(
                "Call length {} ms, shortening to {} ms{}",
                fmt(a),
                fmt(b),
                one("duration_ms")
            ));
        }
    } else if !lengths.is_empty() && lengths.iter().all(|l| *l == lengths[0]) {
        if let Some(t) = &lengths[0] {
            facts.push(format!("Call length {t}{}", one("duration_ms")));
        }
    } else {
        for (c, l) in kinds.iter().zip(&lengths) {
            if let Some(t) = l {
                facts.push(format!("{}length {t}{}", prefix(c), one("duration_ms")));
            }
        }
    }
    if let ([c], false, FormKind::Search) = (kinds.as_slice(), is_constant, form.kind) {
        let rate = c.sweep_rate().map(text::rate);
        facts.extend(rate.map(|rate| format!("Sweep about {rate} kHz/ms")));
    }
    if in_table {
        facts.clear();
        if form.even_interval().is_some() {
            return facts;
        }
    }
    let iv = form.train.and_then(|t| t.interval_ms.as_ref());
    if form.is_ramp() {
        if let Some((a, b)) = iv.and_then(|r| Some((r.max?, r.min?))) {
            facts.push(format!(
                "Call interval {} ms, shrinking to {} ms{}",
                fmt(a),
                fmt(b),
                one("interval_ms")
            ));
        }
    } else if let (Some(_), Some(train), Some(apart)) = (
        form.group_interval_s(),
        form.train,
        iv.and_then(Range::label),
    ) {
        let size = train
            .group_size
            .as_ref()
            .and_then(Range::label)
            .unwrap_or_else(|| form.sequence().len().to_string());
        let between = train.group_interval_ms.as_ref().and_then(Range::label);
        let one = one("interval_ms");
        facts.push(format!("Groups of {size} calls, {apart} ms apart{one}"));
        if let Some(between) = between {
            facts.push(format!("{between} ms between groups{one}"));
        }
    } else if let Some(t) = range_text(iv, "ms") {
        let rate = match (form.kind, form.interval_s()) {
            (FormKind::Buzz, Some(s)) if s > 0.0 => format!(", {} calls per second", fmt(1.0 / s)),
            _ => String::new(),
        };
        facts.push(format!("Call interval {t}{rate}{}", one("interval_ms")));
        let share = form.duty_cycle().map(text::about_share);
        facts.extend(share.map(|share| format!("Duty cycle {share}")));
    }
    if let Some(s) = form.length_s() {
        facts.push(format!("Lasts {}{}", duration_text(s), one("length_ms")));
    }
    facts
}

/// Why a form isn't drawn, when it isn't.
fn not_drawn_reason(form: Form<'static>) -> Option<&'static str> {
    if form.drawable() {
        return None;
    }
    let seq = form.sequence();
    if seq.iter().any(|c| c.shape.len() < 2) {
        Some("Not drawn: no published shape for this call.")
    } else {
        Some("Not drawn: no published call length.")
    }
}

/// `touch`: on a phone or tablet, where there is no Shift key or scroll wheel.
fn out_of_view_text(o: OutOfView, touch: bool) -> String {
    let how = if touch {
        "Zoom out on frequency (pinch two fingers together, one above the other) to see them."
    } else {
        "Zoom out on frequency (Shift + scroll wheel) to see them."
    };
    match o {
        OutOfView::Above => format!("Calls are above the top of the spectrogram. {how}"),
        OutOfView::AboveRecording {
            lo_khz,
            hi_khz,
            top_khz,
        } => format!(
            "Calls are at {} to {} kHz, above the highest frequency in this recording ({} kHz). \
             Zooming will not show them.",
            fmt(lo_khz),
            fmt(hi_khz),
            fmt(top_khz)
        ),
        OutOfView::Below => format!("Calls are below the bottom of the spectrogram. {how}"),
    }
}

/// Step to the previous (-1) or next (+1) species: through the selected
/// species when there are several, else through the region's book (which
/// also selects it and focuses its frequency range).
fn step(state: AppState, delta: i32) {
    let ids = state.bat_book.selected_ids().get_untracked();
    if ids.len() > 1 {
        let cur = state
            .bat_book
            .shown_id()
            .get_untracked()
            .and_then(|id| ids.iter().position(|i| *i == id))
            .unwrap_or(ids.len() - 1) as i32;
        let next = (cur + delta).clamp(0, ids.len() as i32 - 1) as usize;
        state.bat_book.shown_id().set(Some(ids[next].clone()));
        link::chosen_in_book(state, &ids[next]);
        return;
    }
    let region = state.bat_book.region().get_untracked();
    let manifest = get_manifest(region);
    let n = manifest.entries.len();
    if n == 0 {
        return;
    }
    let cur = ids
        .last()
        .and_then(|id| manifest.entries.iter().position(|e| e.id == id.as_str()));
    let next = match cur {
        Some(c) => {
            let nx = c as i32 + delta;
            if nx < 0 || nx >= n as i32 {
                return;
            }
            nx as usize
        }
        // A species from another region's book: step into this one.
        None if delta > 0 => 0,
        None => n - 1,
    };
    let entry = &manifest.entries[next];
    state
        .bat_book
        .selected_ids()
        .set(vec![entry.id.to_string()]);
    state
        .bat_book
        .last_clicked_id()
        .set(Some(entry.id.to_string()));
    state
        .bat_book
        .picked_for_file()
        .set(state.current_file_id());
    link::chosen_in_book(state, entry.id);
    if state.bat_book.auto_focus().get_untracked() {
        if let Some(idx) = state.library.current_index().get_untracked() {
            let nyquist = state
                .library
                .files()
                .with_untracked(|f| f.get(idx).map(|f| f.audio.sample_rate as f64 / 2.0));
            if let Some(nyquist) = nyquist {
                if entry.freq_lo_hz < nyquist {
                    state.push_bat_book_ff(entry.freq_lo_hz, entry.freq_hi_hz.min(nyquist));
                }
            }
        }
    }
}

/// "‹ Europe 12 / 38 › ×": where the shown species is, the step buttons and,
/// with `close`, the close button, which calls it.
fn nav_row(state: AppState, close: Option<Callback<()>>) -> impl IntoView {
    let position = move || {
        let ids = state.bat_book.selected_ids().get();
        if ids.len() > 1 {
            let shown = shown_id(state);
            let pos = shown
                .and_then(|id| ids.iter().position(|i| *i == id))
                .map(|i| i + 1)
                .unwrap_or(ids.len());
            return format!("{pos} of {} selected", ids.len());
        }
        let region = state.bat_book.region().get();
        let manifest = get_manifest(region);
        let pos = ids
            .first()
            .and_then(|id| manifest.entries.iter().position(|e| e.id == id.as_str()));
        match pos {
            Some(p) => format!(
                "{}: {} of {}",
                region.short_label(),
                p + 1,
                manifest.entries.len()
            ),
            // A species from another region's book has no place in this one.
            None => region.short_label().to_string(),
        }
    };
    view! {
        <div class="species-nav">
            <button class="species-step" title="Previous species" aria-label="Previous species"
                on:click=move |ev| { ev.stop_propagation(); step(state, -1); }>"\u{2039}"</button>
            <span class="species-pos">{position}</span>
            <button class="species-step" title="Next species" aria-label="Next species"
                on:click=move |ev| { ev.stop_propagation(); step(state, 1); }>"\u{203a}"</button>
            {close.map(|close| view! {
                <button class="species-close" title="Close (Esc)" aria-label="Close"
                    on:click=move |ev| { ev.stop_propagation(); close.run(()); }>
                    "\u{00d7}"
                </button>
            })}
        </div>
    }
}

/// Name and scientific name.
fn name_block(shown: Memo<Option<Shown>>) -> impl IntoView {
    move || {
        shown.get().map(|s| {
            let sci = s.entry.scientific_name;
            view! {
                <div class="species-names">
                    <div class="species-name">{s.entry.name}</div>
                    {(!sci.is_empty()).then(|| view! { <div class="species-sci"><i>{sci}</i></div> })}
                </div>
            }
        })
    }
}

/// How the species compares with the call that is open in the Calls tab, and
/// what named it, with a link to the call there.
fn call_line(state: AppState, shown: Memo<Option<Shown>>) -> impl IntoView {
    move || {
        let id = shown.get()?.entry.id;
        let named = Names::of(state).known(id, None).sentence();
        let named = named.map(|text| view! { <div class="species-muted">{text}</div> });
        let place = link::open_call(state).and_then(|open| {
            let fits = book::ranked(&open.call, &book::species_of(state.bat_book.region().get()));
            let i = fits.iter().position(|f| f.species.id == id)?;
            let closest = match i {
                0 => "Closest".to_string(),
                i => format!("{} closest", ordinal(i as u32 + 1)),
            };
            let (total, number) = (fits.len(), open.number);
            Some((format!("{closest} of {total} to call {number}"), number))
        });
        let to_call = place.map(|(text, number)| {
            let show = move |ev: web_sys::MouseEvent| {
                ev.stop_propagation();
                state.bat_book.info_open().set(false);
                state.panels.right_collapsed().set(false);
                state.panels.right_tab().set(RightSidebarTab::CallDetection);
            };
            view! {
                <div class="species-muted species-call">
                    {text}
                    <button class="species-call-link" title="Show it in the Calls tab" on:click=show>
                        {format!("Show call {number}")}
                    </button>
                </div>
            }
        });
        Some(view! { {named} {to_call} })
    }
}

/// The species' usual figures beside those of the call that is open in the
/// Calls tab. `None`: there is no such call, the form is no search call, or the
/// species has several kinds of search call, whose figures need a line each.
fn figures_beside_call(state: AppState, s: &Shown, form: Form<'static>) -> Option<AnyView> {
    let open = link::open_call(state)?;
    let sketch = s.sketch?;
    if form.kind != FormKind::Search || sketch.calls.len() != 1 {
        return None;
    }
    let fit = book::fit(&open.call, sketch)?;
    let pointed = state.call_figures.pointed();
    let sound = open.sound.clone();
    let point: Point = Callback::new(move |figure: Option<(Arc<CallFigures>, Measured)>| {
        let what = figure.map(|(call, figure)| PointedAt::Call(call, figure));
        let sound = sound.clone();
        let _ = pointed.try_set(what.map(|what| Arc::new(Pointed { sound, what })));
    });
    let call = Arc::new(open.call.clone());
    Some(comparison(state, point, open.number, &call, &fit, Some(form)).into_any())
}

/// Kinds of call: one button each, when the species has more than search
/// calls. The chosen one is drawn.
fn forms_row(
    state: AppState,
    shown: Memo<Option<Shown>>,
    form: Memo<Option<Form<'static>>>,
) -> impl IntoView {
    move || {
        let sketch = shown.get()?.sketch?;
        let forms = sketch.forms();
        if forms.len() < 2 {
            return None;
        }
        let current = form.get().map(|f| f.key());
        Some(view! {
            <div class="species-forms" role="radiogroup" aria-label="Kind of call">
                {forms.into_iter().map(|f| {
                    let key = f.key();
                    let selected = current.as_ref() == Some(&key);
                    let drawn = f.drawable();
                    view! {
                        <button
                            class="species-form-btn"
                            class:sel=selected
                            class:undrawn=!drawn
                            role="radio"
                            aria-checked=selected.to_string()
                            title=if drawn { "" } else { "Listed, not drawn" }
                            on:click=move |ev| {
                                ev.stop_propagation();
                                state.bat_book.call_form().set(key.clone());
                            }
                        >{f.name()}</button>
                    }
                }).collect_view()}
            </div>
        })
    }
}

/// Everything below the name and kinds of call: the shown kind's facts,
/// warnings, the description, and sources.
fn body(
    state: AppState,
    shown: Memo<Option<Shown>>,
    form: Memo<Option<Form<'static>>>,
    warning: Signal<Option<String>>,
) -> impl IntoView {
    let details_open = RwSignal::new(false);
    let facts = move || {
        let Some(s) = shown.get() else { return None };
        let Some(f) = form.get() else {
            let msg = if s.entry.echolocates {
                "No sketch of this species' calls yet."
            } else {
                "Doesn't echolocate."
            };
            return Some(view! { <div class="species-muted">{msg}</div> }.into_any());
        };
        let table = figures_beside_call(state, &s, f);
        let is_constant = s.sketch.is_some_and(book::is_constant);
        let lines = form_facts(f, table.is_some(), is_constant);
        let reason = not_drawn_reason(f);
        // Names the drawing (and which kind of call it is), for a reader
        // who takes it for part of the recording.
        let caption = f.drawable().then(|| {
            if f.kind == FormKind::Search {
                "Typical search calls".to_string()
            } else {
                format!("Typical {}", f.name().to_lowercase())
            }
        });
        Some(
            view! {
                {caption.map(|c| view! { <div class="species-muted">{c}</div> })}
                {table}
                <div class="species-facts">
                    {lines.into_iter().map(|l| view! { <div>{l}</div> }).collect_view()}
                    {reason.map(|r| view! { <div class="species-muted">{r}</div> })}
                </div>
            }
            .into_any(),
        )
    };
    let about = move || {
        let s = shown.get()?;
        let e = &s.entry;
        let kind = [e.family, e.call_type]
            .iter()
            .filter(|t| !t.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(", ");
        Some(view! {
            <div class="species-desc">{e.description}</div>
            {(!kind.is_empty()).then(|| view! { <div class="species-muted">{kind}</div> })}
        })
    };
    let sources = move || {
        let sketch = shown.get()?.sketch?;
        let f = form.get()?;
        let list = f.sources(&sketch.sources);
        let notes = f.notes.or(if f.kind == FormKind::Search {
            sketch.notes.as_deref()
        } else {
            None
        });
        let n = list.len();
        let toggle = move |ev: web_sys::MouseEvent| {
            ev.stop_propagation();
            details_open.update(|v| *v = !*v);
        };
        Some(view! {
            <button class="species-details-btn" on:click=toggle aria-expanded=move || details_open.get().to_string()>
                {move || if details_open.get() { "\u{25be} " } else { "\u{25b8} " }}
                {format!("{n} source{} and notes", if n == 1 { "" } else { "s" })}
            </button>
            {move || details_open.get().then(|| view! {
                <div class="species-details">
                    {notes.map(|t| view! { <p>{t}</p> })}
                    <ol class="species-sources">
                        {list.iter().map(|src| {
                            let cite = src.citation.clone();
                            match &src.url {
                                Some(u) => view! {
                                    <li><a href=u.clone() target="_blank" rel="noopener">{cite}</a></li>
                                }.into_any(),
                                None => view! { <li>{cite}</li> }.into_any(),
                            }
                        }).collect_view()}
                    </ol>
                </div>
            })}
        })
    };
    view! {
        {facts}
        {move || warning.get().map(|w| view! { <div class="species-warn">{w}</div> })}
        {about}
        {sources}
        <div class="species-muted species-draft">"Draft. May contain errors."</div>
    }
}

/// Draws the calls of `lay` with a soft glow, harmonics fainter by their
/// level. `y_of` maps kHz to a y position, CSS px.
pub(crate) fn draw_calls(
    ctx: &web_sys::CanvasRenderingContext2d,
    lay: &StripLayout<'_>,
    y_of: impl Fn(f64) -> f64,
    line: [u8; 3],
) {
    ctx.set_line_cap("round");
    ctx.set_line_join("round");
    for placed in &lay.calls {
        if lay.too_small {
            // Too small to draw the shape: mark where each call is, so the
            // spacing of the train still shows.
            let (lo, hi) = (0..=8).fold((f64::MAX, f64::MIN), |(lo, hi), i| {
                let k = placed.khz_at(i as f64 / 8.0);
                (lo.min(k), hi.max(k))
            });
            ctx.set_stroke_style_str(&rgba(line, 0.9));
            ctx.set_line_width(1.5);
            ctx.begin_path();
            ctx.move_to(placed.x, y_of(hi));
            ctx.line_to(placed.x, y_of(lo));
            ctx.stroke();
            continue;
        }
        let n = ((placed.width * 2.0).ceil() as usize).clamp(12, 400);
        let mut layers: Vec<(f64, f64)> = vec![(1.0, 1.0)];
        for h in &placed.call.harmonics {
            layers.push((
                h.multiple,
                10f64.powf(h.relative_db / 20.0).clamp(0.05, 1.0),
            ));
        }
        for (mult, gain) in layers {
            ctx.set_shadow_color(&rgba(line, 0.6 * gain));
            ctx.set_shadow_blur(6.0);
            ctx.set_line_width(2.5);
            for i in 0..n {
                let t0 = i as f64 / n as f64;
                let t1 = (i + 1) as f64 / n as f64;
                // Softer at both ends of the call, as a call fades in and out.
                let mid = (t0 + t1) / 2.0;
                let env = (std::f64::consts::PI * mid).sin().powf(0.6).max(0.25);
                ctx.set_stroke_style_str(&rgba(line, env * gain));
                ctx.begin_path();
                ctx.move_to(placed.x + t0 * placed.width, y_of(placed.khz_at(t0) * mult));
                ctx.line_to(placed.x + t1 * placed.width, y_of(placed.khz_at(t1) * mult));
                ctx.stroke();
            }
        }
        ctx.set_shadow_blur(0.0);
    }
}

/// A canvas's 2D context, scaled for the device's pixel ratio, after sizing
/// the canvas to `w` by `h` CSS px.
pub(crate) fn sized_context(
    el: &web_sys::HtmlCanvasElement,
    w: f64,
    h: f64,
) -> Option<web_sys::CanvasRenderingContext2d> {
    let dpr = web_sys::window()
        .map(|w| w.device_pixel_ratio())
        .unwrap_or(1.0);
    el.set_width((w * dpr).round() as u32);
    el.set_height((h * dpr).round() as u32);
    let ctx = el
        .get_context("2d")
        .ok()
        .flatten()
        .and_then(|c| c.dyn_into::<web_sys::CanvasRenderingContext2d>().ok())?;
    let _ = ctx.set_transform(dpr, 0.0, 0.0, dpr, 0.0, 0.0);
    Some(ctx)
}

/// The calls of `form` stretched in time to fill `w` CSS px, and the scale
/// that takes, CSS px per second. A train whose calls would be under
/// `CARD_MIN_CALL_PX` wide shows fewer calls instead.
fn card_layout(form: Form<'static>, w: f64) -> Option<(StripLayout<'static>, f64)> {
    let unbounded = StripWidth {
        fit: f64::INFINITY,
        min: 0.0,
        cap: f64::INFINITY,
        always: 1,
    };
    // At 1000 px per second, 1 px is 1 ms.
    let probe = call_sketch::layout_in(form, 1000.0, unbounded);
    let last = probe.calls.last()?;
    let span_s = (last.x + last.width - STRIP_PAD) / 1000.0;
    if span_s <= 0.0 || w <= 2.0 * STRIP_PAD {
        return None;
    }
    let narrowest_s = probe
        .calls
        .iter()
        .map(|c| c.width)
        .fold(f64::INFINITY, f64::min)
        / 1000.0;
    let mut px_per_s = (w - 2.0 * STRIP_PAD) / span_s;
    if narrowest_s > 0.0 && narrowest_s * px_per_s < CARD_MIN_CALL_PX {
        px_per_s = CARD_MIN_CALL_PX / narrowest_s;
    }
    // Half a pixel spare, so rounding doesn't drop the last call.
    let size = StripWidth {
        fit: w + 0.5,
        min: 0.0,
        cap: w,
        always: 1,
    };
    Some((call_sketch::layout_in(form, px_per_s, size), px_per_s))
}

/// Gap between kHz gridlines: the smallest round step that gives at most
/// `max_lines` lines over `range_khz`.
pub(crate) fn khz_step(range_khz: f64, max_lines: f64) -> f64 {
    [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0]
        .into_iter()
        .find(|s| range_khz / s <= max_lines)
        .unwrap_or(200.0)
}

/// Length of the time scale bar, ms: the longest round length up to a third
/// of `span_ms`.
pub(crate) fn scale_bar_ms(span_ms: f64) -> f64 {
    [
        1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0,
    ]
    .into_iter()
    .rev()
    .find(|ms| *ms <= span_ms / 3.0)
    .unwrap_or(1.0)
}

/// Draws `form` large in the species card: frequency gridlines with kHz
/// labels on the left, the calls stretched in time to fill the width, and a
/// time scale bar, since the time scale isn't the recording's.
fn draw_card_sketch(el: &web_sys::HtmlCanvasElement, form: Form<'static>, w: f64, cmap: Colormap) {
    let h = CARD_SKETCH_H;
    let Some(ctx) = sized_context(el, w, h) else {
        return;
    };
    let plot_w = w - CARD_AXIS_W;
    let Some((lay, px_per_s)) = card_layout(form, plot_w) else {
        return;
    };
    let Some((lo, hi)) = drawn_khz_extent(form) else {
        return;
    };
    let pad = ((hi - lo) * 0.15).max(3.0);
    let (lo, hi) = ((lo - pad).max(0.0), hi + pad);
    let (top, bottom) = (8.0, h - CARD_SCALE_H);
    let y_of = move |khz: f64| bottom - (khz - lo) / (hi - lo) * (bottom - top);

    ctx.set_fill_style_str(&rgba(cmap.apply(16), 1.0));
    ctx.fill_rect(CARD_AXIS_W, 0.0, plot_w, h);

    // Frequency gridlines and their labels.
    ctx.set_font("11px sans-serif");
    ctx.set_text_align("right");
    ctx.set_text_baseline("middle");
    ctx.set_line_width(1.0);
    let step = khz_step(hi - lo, 4.0);
    let mut k = (lo / step).ceil() * step;
    while k <= hi {
        let y = y_of(k).round() + 0.5;
        ctx.set_stroke_style_str("rgba(255,255,255,0.14)");
        ctx.begin_path();
        ctx.move_to(CARD_AXIS_W, y);
        ctx.line_to(w, y);
        ctx.stroke();
        ctx.set_fill_style_str("#9a9a9a");
        let _ = ctx.fill_text(&format!("{} kHz", fmt(k)), CARD_AXIS_W - 6.0, y);
        k += step;
    }

    let _ = ctx.translate(CARD_AXIS_W, 0.0);
    draw_calls(&ctx, &lay, y_of, cmap.apply(240));

    // Time scale bar at the bottom right, with its length.
    let span_ms = (plot_w - 2.0 * STRIP_PAD) / px_per_s * 1000.0;
    let bar_ms = scale_bar_ms(span_ms);
    let bar_px = bar_ms / 1000.0 * px_per_s;
    let x1 = plot_w - STRIP_PAD;
    let y = h - CARD_SCALE_H / 2.0;
    ctx.set_stroke_style_str("#bbb");
    ctx.set_line_width(2.0);
    ctx.begin_path();
    ctx.move_to(x1 - bar_px, y);
    ctx.line_to(x1, y);
    ctx.stroke();
    ctx.set_fill_style_str("#bbb");
    let _ = ctx.fill_text(&duration_text(bar_ms / 1000.0), x1 - bar_px - 6.0, y);
}

/// The text with its first letter in lower case: "Search calls" written
/// inside a line, after the species' name.
pub(crate) fn lower_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The species `gate` allows to be shown: the chosen one, with its sketch.
fn shown_memo(
    state: AppState,
    gate: impl Fn() -> bool + Send + Sync + 'static,
) -> Memo<Option<Shown>> {
    Memo::new(move |_| {
        if !gate() {
            return None;
        }
        let id = shown_id(state)?;
        let entry = entry_for(state, &id)?;
        Some(Shown {
            entry,
            sketch: call_sketch::for_species(&id),
        })
    })
}

/// Widest lane for `shared` CSS px of lane and spectrogram together, a
/// multiple of `LANE_STEP`.
fn lane_cap(shared: f64) -> f64 {
    ((shared * LANE_MAX_FRACTION / LANE_STEP).floor() * LANE_STEP).max(LANE_MIN_W)
}

/// What the lane and the floating drawing draw, and where. Made once per
/// spectrogram by [`sketch_model`].
#[derive(Clone, Copy)]
pub struct SketchModel {
    shown: Memo<Option<Shown>>,
    form: Memo<Option<Form<'static>>>,
    scale: Memo<Option<ViewScale>>,
    /// No lane: the drawing floats over the spectrogram.
    below: Memo<bool>,
    layout: Memo<Option<StripLayout<'static>>>,
    /// Top and bottom of the drawn calls with their harmonics and glow, CSS
    /// px, when they are in the visible frequency range.
    band: Memo<Option<(f64, f64)>>,
    /// The lane's width as shown, CSS px, while there is a lane.
    lane_w: RwSignal<Option<f64>>,
}

/// The drawing's model for the spectrogram whose canvas is `canvas_ref`.
/// `body_ref` is the row that holds the lane and the spectrogram: its width
/// is theirs together, which the lane doesn't change.
pub fn sketch_model(
    state: AppState,
    canvas_ref: NodeRef<leptos::html::Canvas>,
    body_ref: NodeRef<leptos::html::Div>,
) -> SketchModel {
    let open = Memo::new(move |_| panel_open(state));
    let shown = shown_memo(state, move || open.get());
    let form = Memo::new(move |_| shown.get()?.sketch.map(|s| chosen_form(s, state)));

    let view_size = state.bat_book.spect_size();
    Effect::new(move |_| {
        let Some(el) = body_ref.get() else { return };
        let el: web_sys::HtmlElement = el.into();
        let read = {
            let el = el.clone();
            move || SpectSize {
                w: el.client_width() as f64,
                h: el.client_height() as f64,
            }
        };
        view_size.set(read());
        let cb = wasm_bindgen::closure::Closure::<dyn Fn(js_sys::Array)>::new(
            move |_e: js_sys::Array| {
                let now = read();
                // try_*: the observer may fire after this component is gone.
                if view_size.try_get_untracked().is_some_and(|old| old != now) {
                    view_size.try_set(now);
                }
            },
        );
        if let Ok(obs) = web_sys::ResizeObserver::new(cb.as_ref().unchecked_ref()) {
            obs.observe(&el);
            on_cleanup(move || obs.disconnect());
        }
        cb.forget();
    });

    // None until the main canvas has a size.
    let scale = Memo::new(move |_| {
        let _ = view_size.get();
        let _ = state.viewmode.spectrogram_canvas_width().get();
        let zoom = state.view.zoom_level().get();
        let idx = state.library.current_index().get()?;
        let (time_res, file_max) = state.library.files().with(|files| {
            files
                .get(idx)
                .map(|f| (f.spectrogram.time_resolution, f.spectrogram.max_freq))
        })?;
        let max_f = state.view.max_display_freq().get().unwrap_or(file_max);
        let min_f = state.view.min_display_freq().get().unwrap_or(0.0);
        let canvas = canvas_ref.get()?;
        let el: &web_sys::HtmlCanvasElement = canvas.as_ref();
        let (css_w, css_h) = (el.client_width() as f64, el.client_height() as f64);
        if css_w <= 0.0 || css_h <= 0.0 || time_res <= 0.0 {
            return None;
        }
        // zoom is CSS px per spectrogram column (the canvas has one backing
        // px per CSS px). Not taken from the canvas's width, which changes
        // with the lane's.
        Some(ViewScale {
            px_per_s: zoom / time_res,
            min_hz: min_f,
            max_hz: max_f,
            file_max_hz: file_max,
            css_w,
            css_h,
            heard: crate::heard_axis::heard_axis(&state),
            floor: crate::view_3d::floor(state, css_w, css_h),
        })
    });

    let below = Memo::new(move |_| text_below(state));

    // The width the lane needs at this zoom: one call of the chosen kind (the
    // first calls of a sequence) with its padding, at least `LANE_MIN_W`.
    let lane_target = Memo::new(move |_| {
        if below.get() || shown.get().is_none() {
            return None;
        }
        let sc = scale.get()?;
        let cap = lane_cap(view_size.get().w);
        let w = form.get().filter(|f| f.drawable()).map_or(LANE_MIN_W, |f| {
            call_sketch::needed_width(f, sc.px_per_s, LANE_MIN_W, cap)
        });
        Some(((w / LANE_STEP).ceil() * LANE_STEP).clamp(LANE_MIN_W, cap))
    });

    // The lane's width as shown. It follows `lane_target` straight away,
    // except during a zoom: then it waits until the zoom has been still for
    // `LANE_SETTLE_MS`, so the spectrogram's left edge doesn't move while the
    // user is zooming.
    let lane_w = RwSignal::new(None::<f64>);
    let settle = StoredValue::new(None::<TimeoutHandle>);
    let zoomed_at = StoredValue::new(f64::NEG_INFINITY);
    Effect::new(move |prev_zoom: Option<f64>| {
        let zoom = state.view.zoom_level().get();
        let target = lane_target.get();
        let now = js_sys::Date::now();
        if prev_zoom.is_some_and(|z| z != zoom) {
            zoomed_at.set_value(now);
        }
        if let Some(h) = settle.get_value() {
            h.clear();
            settle.set_value(None);
        }
        let shown_w = lane_w.get_untracked();
        if shown_w == target {
            return zoom;
        }
        let wait = zoomed_at.get_value() + LANE_SETTLE_MS - now;
        if shown_w.is_some() && target.is_some() && wait > 0.0 {
            let apply = move || {
                // try_*: the lane may be gone by then.
                if let Some(t) = lane_target.try_get_untracked() {
                    lane_w.try_set(t);
                }
            };
            let delay = std::time::Duration::from_millis(wait.ceil() as u64);
            settle.set_value(set_timeout_with_handle(apply, delay).ok());
        } else {
            lane_w.set(target);
        }
        zoom
    });

    let layout = Memo::new(move |_| {
        let f = form.get()?;
        if !f.drawable() {
            return None;
        }
        let sc = scale.get()?;
        let w = if below.get() {
            let cap = (sc.css_w * FLOAT_MAX_FRACTION).max(FLOAT_MIN_W);
            call_sketch::needed_width(f, sc.px_per_s, FLOAT_MIN_W, cap)
        } else {
            lane_w.get()?
        };
        Some(call_sketch::layout_one(f, sc.px_per_s, w))
    });
    Effect::new(move |_| {
        let w = lane_w.get().unwrap_or(0.0);
        if state.bat_book.lane_px().get_untracked() != w {
            state.bat_book.lane_px().set(w);
        }
    });

    let out_of_view = Memo::new(move |_| {
        let f = form.get()?;
        let (lo, hi) = f.khz_extent()?;
        // A harmonic in view counts as the calls being in view.
        let (drawn_lo, drawn_hi) = drawn_khz_extent(f)?;
        layout.get()?;
        let sc = scale.get()?;
        let lo_hz = lo * 1000.0;
        if lo_hz > sc.file_max_hz {
            Some(OutOfView::AboveRecording {
                lo_khz: lo,
                hi_khz: hi,
                top_khz: sc.file_max_hz / 1000.0,
            })
        } else if sc.picture_hz(drawn_lo) > sc.max_hz {
            Some(OutOfView::Above)
        } else if sc.picture_hz(drawn_hi) < sc.min_hz {
            Some(OutOfView::Below)
        } else {
            None
        }
    });

    let band = Memo::new(move |_| {
        if out_of_view.get().is_some() {
            return None;
        }
        let sc = scale.get()?;
        let f = form.get()?;
        layout.get()?;
        let (lo, hi) = drawn_khz_extent(f)?;
        let top = (sc.y_of(hi) - BAND_MARGIN).clamp(0.0, sc.css_h);
        let bottom = (sc.y_of(lo) + BAND_MARGIN).clamp(0.0, sc.css_h);
        (bottom > top).then_some((top, bottom))
    });

    // One warning at a time: when the calls are outside the frequency range,
    // their width doesn't matter.
    let warning = Memo::new(move |_| {
        if let Some(o) = out_of_view.get() {
            return Some(out_of_view_text(o, state.status.is_mobile().get()));
        }
        // A sequence (a buzz, a trill) cut off at the lane's edge is not
        // warned of: the lane draws the start of a sequence by design, and
        // the species text gives its length ("Lasts 300 ms").
        let lay = layout.get()?;
        lay.too_small.then(|| {
            "Calls are under 2 pixels wide at this zoom. Zoom in on time to see them.".to_string()
        })
    });
    Effect::new(move |_| {
        let w = warning.get();
        if state.bat_book.panel_warning().get_untracked() != w {
            state.bat_book.panel_warning().set(w);
        }
    });

    on_cleanup(move || {
        if let Some(Some(h)) = settle.try_get_value() {
            h.clear();
        }
        // No spectrogram: no lane, nothing to measure, nothing to warn of.
        state.bat_book.spect_size().try_set(SpectSize::default());
        state.bat_book.lane_px().try_set(0.0);
        state.bat_book.panel_warning().try_set(None);
    });

    SketchModel {
        shown,
        form,
        scale,
        below,
        layout,
        band,
        lane_w,
    }
}

/// Writes the species' name in the lane, `w` by `h` CSS px, in the larger
/// free part above or below the calls (`band`) and clear of the close
/// button: across the lane when it fits, else written upwards. Tries the
/// name with the kind of call, then the name alone. Returns the top and
/// bottom of the text, CSS px, or None when neither fits.
fn draw_lane_label(
    ctx: &web_sys::CanvasRenderingContext2d,
    w: f64,
    h: f64,
    band: Option<(f64, f64)>,
    close_at_top: bool,
    name: &str,
    kind: Option<&str>,
) -> Option<(f64, f64)> {
    let parts = match band {
        Some((top, bottom)) => vec![(0.0, top), (bottom, h)],
        None => vec![(0.0, h)],
    };
    let mut parts: Vec<(f64, f64)> = parts
        .into_iter()
        .map(|(a, b)| {
            let a = if close_at_top { a.max(CLOSE_ROOM) } else { a };
            let b = if close_at_top {
                b
            } else {
                b.min(h - CLOSE_ROOM)
            };
            (a + LABEL_PAD, b - LABEL_PAD)
        })
        .filter(|(a, b)| b > a)
        .collect();
    parts.sort_by(|x, y| (y.1 - y.0).total_cmp(&(x.1 - x.0)));
    let mut texts = Vec::new();
    if let Some(k) = kind {
        texts.push(format!("{name} \u{b7} {k}"));
    }
    texts.push(name.to_string());

    ctx.set_font(LABEL_FONT);
    ctx.set_text_align("center");
    ctx.set_text_baseline("middle");
    ctx.set_fill_style_str("#cfcfcf");
    let room_w = w - 2.0 * LABEL_PAD;
    for t in &texts {
        let tw = ctx.measure_text(t).ok()?.width();
        for &(a, b) in &parts {
            let mid = (a + b) / 2.0;
            if tw <= room_w && b - a >= LABEL_LINE {
                let _ = ctx.fill_text(t, w / 2.0, mid);
                return Some((mid - LABEL_LINE / 2.0, mid + LABEL_LINE / 2.0));
            }
            if tw <= b - a && room_w >= LABEL_LINE {
                ctx.save();
                let _ = ctx.translate(w / 2.0, mid);
                let _ = ctx.rotate(-std::f64::consts::FRAC_PI_2);
                let _ = ctx.fill_text(t, 0.0, 0.0);
                ctx.restore();
                return Some((mid - tw / 2.0, mid + tw / 2.0));
            }
        }
    }
    None
}

/// The lane between the kHz scale and the spectrogram: the chosen species'
/// typical calls at the recording's scale, its name, and a close button.
/// Pressing it opens the species text.
#[component]
pub fn SpeciesLane(model: SketchModel) -> impl IntoView {
    let state = expect_context::<AppState>();
    let draw_ref = NodeRef::<leptos::html::Canvas>::new();
    // Top and bottom of the name as drawn, CSS px; read by the tests.
    let label_box = RwSignal::new(None::<(f64, f64)>);

    // The close button goes at the top, unless the calls reach it there and
    // there is room under them.
    let close_at_top = Memo::new(move |_| {
        let Some(sc) = model.scale.get() else {
            return true;
        };
        match model.band.get() {
            Some((top, bottom)) => top >= CLOSE_ROOM || sc.css_h - bottom < CLOSE_ROOM,
            None => true,
        }
    });

    // The name, and the kind of call drawn.
    let label = Memo::new(move |_| {
        let s = model.shown.get()?;
        let kind = model
            .form
            .get()
            .filter(|f| f.drawable())
            .map(|f| lower_first(f.name()));
        Some((s.entry.name.to_string(), kind))
    });

    Effect::new(move |_| {
        let (Some(w), Some(sc)) = (model.lane_w.get(), model.scale.get()) else {
            return;
        };
        let lay = model.layout.get();
        let band = model.band.get();
        let at_top = close_at_top.get();
        let text = label.get();
        let cmap = sketch_colormap(state);
        let Some(canvas) = draw_ref.get() else {
            return;
        };
        let el: &web_sys::HtmlCanvasElement = canvas.as_ref();
        let h = sc.css_h;
        let Some(ctx) = sized_context(el, w, h) else {
            return;
        };
        ctx.set_fill_style_str(&rgba(cmap.apply(16), 1.0));
        ctx.fill_rect(0.0, 0.0, w, h);
        if let Some(lay) = &lay {
            draw_calls(&ctx, lay, |khz| sc.y_of(khz), cmap.apply(240));
        }
        let placed = text.and_then(|(name, kind)| {
            draw_lane_label(&ctx, w, h, band, at_top, &name, kind.as_deref())
        });
        label_box.set(placed);
    });

    let name = move || label.get().map(|(n, _)| n).unwrap_or_default();
    let described = move || match label.get() {
        Some((n, Some(k))) => format!("Typical {k} of {n}"),
        Some((n, None)) => n,
        None => String::new(),
    };
    let fmt_box = |b: Option<(f64, f64)>| b.map(|(t, b)| format!("{t:.1},{b:.1}"));

    view! {
        <Show when=move || model.lane_w.get().is_some()>
            <div
                class="species-lane"
                style:width=move || format!("{}px", model.lane_w.get().unwrap_or(0.0))
                role="button"
                tabindex="0"
                title=move || format!("Open {} in the Bat book tab", name())
                aria-label=described
                data-band=move || fmt_box(model.band.get())
                data-label=move || fmt_box(label_box.get())
                data-close=move || if close_at_top.get() { "top" } else { "bottom" }
                on:click=move |_| open_species_text(state)
                // Scrolling and zooming over the lane act on the spectrogram:
                // the lane's width changes with the zoom, so a pointer near
                // the spectrogram's left edge can end up over the lane.
                on:wheel=move |ev: web_sys::WheelEvent| {
                    crate::components::spectrogram_events::on_wheel(ev, state)
                }
                on:keydown=move |ev: web_sys::KeyboardEvent| {
                    if ev.key() == "Enter" || ev.key() == " " {
                        ev.prevent_default();
                        open_species_text(state);
                    }
                }
            >
                <canvas node_ref=draw_ref class="species-lane-canvas"/>
                <button
                    class="species-lane-close"
                    class:at-bottom=move || !close_at_top.get()
                    title="Hide typical calls (B)"
                    aria-label="Hide typical calls"
                    on:click=move |ev| {
                        ev.stop_propagation();
                        state.bat_book.open().set(false);
                    }
                >"\u{00d7}"</button>
            </div>
        </Show>
    }
}

/// Phones and small windows: the chosen species' typical calls float over
/// the spectrogram, see-through, at the recording's kHz scale. Dragging
/// moves them sideways; a tap opens the species card.
#[component]
pub fn SpeciesFloat(model: SketchModel) -> impl IntoView {
    let state = expect_context::<AppState>();
    let draw_ref = NodeRef::<leptos::html::Canvas>::new();

    // Top, width and height, CSS px. Moving the drawing doesn't change it,
    // so moving doesn't redraw.
    let size = Memo::new(move |_| {
        if !model.below.get() {
            return None;
        }
        let sc = model.scale.get()?;
        let lay = model.layout.get()?;
        let (top, bottom) = model.band.get()?;
        Some((top, lay.width.min(sc.css_w), bottom - top))
    });
    let max_left = Memo::new(move |_| {
        let sc = model.scale.get()?;
        let (_, w, _) = size.get()?;
        Some((sc.css_w - w).max(0.0))
    });
    // Starts at the right of the view; stays where it was dragged to.
    let left = Memo::new(move |_| {
        let max = max_left.get()?;
        let left = state
            .bat_book
            .float_left()
            .get()
            .unwrap_or(max - FLOAT_START_GAP);
        Some(left.clamp(0.0, max))
    });

    Effect::new(move |_| {
        let (Some((top, w, h)), Some(sc), Some(lay)) =
            (size.get(), model.scale.get(), model.layout.get())
        else {
            return;
        };
        let cmap = sketch_colormap(state);
        let Some(canvas) = draw_ref.get() else {
            return;
        };
        let Some(ctx) = sized_context(canvas.as_ref(), w, h) else {
            return;
        };
        ctx.clear_rect(0.0, 0.0, w, h);
        draw_calls(&ctx, &lay, |khz| sc.y_of(khz) - top, cmap.apply(240));
    });

    // (pointer x at the press, left edge at the press, moved past TAP_SLOP)
    let drag = StoredValue::new(None::<(f64, f64, bool)>);
    let on_down = move |ev: web_sys::PointerEvent| {
        ev.stop_propagation();
        let Some(l) = left.get_untracked() else {
            return;
        };
        drag.set_value(Some((ev.client_x() as f64, l, false)));
        if let Some(el) = ev
            .current_target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
        {
            let _ = el.set_pointer_capture(ev.pointer_id());
        }
    };
    let on_move = move |ev: web_sys::PointerEvent| {
        let Some((x0, l0, moved)) = drag.get_value() else {
            return;
        };
        let dx = ev.client_x() as f64 - x0;
        if !moved && dx.abs() < TAP_SLOP {
            return;
        }
        drag.set_value(Some((x0, l0, true)));
        let max = max_left.get_untracked().unwrap_or(0.0);
        state
            .bat_book
            .float_left()
            .set(Some((l0 + dx).clamp(0.0, max)));
    };
    let on_up = move |_: web_sys::PointerEvent| {
        if let Some((_, _, moved)) = drag.get_value() {
            drag.set_value(None);
            if !moved {
                open_species_text(state);
            }
        }
    };
    let close_below = move || size.get().is_some_and(|(top, _, _)| top < FLOAT_CLOSE_ROOM);
    let described = move || {
        let name = model.shown.get().map(|s| s.entry.name).unwrap_or_default();
        let kind = model
            .form
            .get()
            .map(|f| lower_first(f.name()))
            .unwrap_or_default();
        format!("Typical {kind} of {name}. Tap to open its description, drag to move sideways")
    };

    view! {
        <Show when=move || size.get().is_some()>
            <div
                class="species-float"
                role="button"
                aria-label=described
                style:left=move || format!("{}px", left.get().unwrap_or(0.0))
                style:top=move || format!("{}px", size.get().map_or(0.0, |s| s.0))
                style:width=move || format!("{}px", size.get().map_or(0.0, |s| s.1))
                style:height=move || format!("{}px", size.get().map_or(0.0, |s| s.2))
                on:pointerdown=on_down
                on:pointermove=on_move
                on:pointerup=on_up
                on:pointercancel=move |_| drag.set_value(None)
            >
                <canvas node_ref=draw_ref class="species-float-canvas"/>
                <button
                    class="species-float-close"
                    class:below=close_below
                    title="Hide typical calls"
                    aria-label="Hide typical calls"
                    on:pointerdown=|ev: web_sys::PointerEvent| ev.stop_propagation()
                    on:click=move |ev| {
                        ev.stop_propagation();
                        state.bat_book.open().set(false);
                    }
                >"\u{00d7}"</button>
            </div>
        </Show>
    }
}

/// The chosen species' text: step buttons, names, kinds of call, the calls
/// drawn large, facts, description and sources. In the species card and the
/// Bat book tab. `close` adds a close button to the step row.
#[component]
pub fn SpeciesText(#[prop(optional)] close: Option<Callback<()>>) -> impl IntoView {
    let state = expect_context::<AppState>();
    let shown = shown_memo(state, move || state.bat_book.ref_open().get());
    let form = Memo::new(move |_| shown.get()?.sketch.map(|s| chosen_form(s, state)));
    let warning = Signal::derive(move || state.bat_book.panel_warning().get());
    let has_species = Memo::new(move |_| shown.get().is_some());
    let drawable = Memo::new(move |_| form.get().is_some_and(|f| f.drawable()));

    // The drawing fills the text's width; follow it.
    let sketch_ref = NodeRef::<leptos::html::Canvas>::new();
    let sketch_w = RwSignal::new(0.0);
    Effect::new(move |_| {
        let Some(el) = sketch_ref.get() else { return };
        let canvas: web_sys::HtmlCanvasElement = el.into();
        let read = {
            let canvas = canvas.clone();
            move || {
                let w = canvas.client_width() as f64;
                // try_*: the observer may fire after this component is gone.
                if sketch_w.try_get_untracked().is_some_and(|old| old != w) {
                    sketch_w.try_set(w);
                }
            }
        };
        read();
        let cb = wasm_bindgen::closure::Closure::<dyn Fn(js_sys::Array)>::new(
            move |_e: js_sys::Array| read(),
        );
        if let Ok(obs) = web_sys::ResizeObserver::new(cb.as_ref().unchecked_ref()) {
            obs.observe(&canvas);
            on_cleanup(move || obs.disconnect());
        }
        cb.forget();
    });
    Effect::new(move |_| {
        let w = sketch_w.get();
        let (Some(f), Some(el)) = (form.get(), sketch_ref.get()) else {
            return;
        };
        if w > 0.0 && f.drawable() {
            draw_card_sketch(el.as_ref(), f, w, sketch_colormap(state));
        }
    });

    move || {
        has_species.get().then(|| {
            view! {
                <div class="species-card-head">
                    {nav_row(state, close)}
                    {name_block(shown)}
                    {call_line(state, shown)}
                    {forms_row(state, shown, form)}
                </div>
                {move || drawable.get().then(|| view! {
                    <canvas class="species-card-sketch" node_ref=sketch_ref></canvas>
                })}
                {body(state, shown, form, warning)}
            }
        })
    }
}

/// The species card: a bottom sheet with the species text. The species
/// text on phones and in small windows (`text_in_card`).
#[component]
pub fn SpeciesInfoCard() -> impl IntoView {
    let state = expect_context::<AppState>();
    let open = state.bat_book.info_open();

    // Close when there's nothing to show, or the window is big enough for
    // the Bat book tab.
    Effect::new(move |_| {
        let nothing = !state.bat_book.ref_open().get()
            || state.bat_book.selected_ids().with(|ids| ids.is_empty());
        if open.get() && (nothing || !text_in_card(state)) {
            open.set(false);
        }
    });

    let close = Callback::new(move |()| open.set(false));

    view! {
        <div
            class=move || if open.get() { "species-card-backdrop open" } else { "species-card-backdrop" }
            on:click=move |_| close.run(())
        ></div>
        <div
            class=move || if open.get() { "species-card species-text open" } else { "species-card species-text" }
            style=format!("--cf-typical: {TYPICAL_COLOR}")
            role="dialog"
            aria-label="Species"
            inert=move || !open.get()
        >
            <SpeciesText close=close/>
        </div>
    }
}

/// The right sidebar's Bat book tab: the chosen species' text.
#[component]
pub fn BatBookPanel() -> impl IntoView {
    let state = expect_context::<AppState>();
    let has_species = move || {
        state.bat_book.ref_open().get() && !state.bat_book.selected_ids().with(|ids| ids.is_empty())
    };
    // The call that was open in the Calls tab stays marked in the picture, with
    // the typical call of the species that this tab shows over it.
    Effect::new(move |_| {
        let open = link::open_call(state);
        let id = has_species().then(|| shown_id(state)).flatten();
        let marked = open.map(|open| {
            let sketch = id.as_deref().and_then(call_sketch::for_species);
            let fit = sketch.and_then(|s| book::fit(&open.call, s));
            let in_metadata = link::in_metadata(state).map(|s| s.id.as_str()) == id.as_deref();
            Arc::new(ShownCall {
                sound: open.sound.clone(),
                typical: fit.and_then(|f| f.place(&open.call, in_metadata)),
                beside: Vec::new(),
                call: open.call.clone(),
            })
        });
        state.call_figures.shown().set(marked);
    });
    on_cleanup(move || {
        let _ = state.call_figures.pointed().try_set(None);
        let _ = state.call_figures.shown().try_set(None);
    });
    view! {
        <div
            class="sidebar-panel bat-book-panel species-text"
            style=format!("--cf-typical: {TYPICAL_COLOR}")
        >
            <Show
                when=has_species
                fallback=move || view! {
                    <div class="bat-book-empty">
                        <div>"No species chosen."</div>
                        <button
                            class="bat-book-empty-btn"
                            on:click=move |ev: web_sys::MouseEvent| {
                                ev.stop_propagation();
                                SettingsPlace::Menu(LayerPanel::BatBook).open(state);
                            }
                        >"Choose species"</button>
                    </div>
                }
            >
                <SpeciesText/>
            </Show>
        </div>
    }
}
