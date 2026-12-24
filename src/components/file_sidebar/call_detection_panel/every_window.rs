//! The "Every window" fold: each window's best match, in time order. Those
//! below the minimum confidence are grey and marked "low".

use super::listed::Listed;
use super::rows::{class_name, flag_cell, flag_header, low_before, row_swatch, show_window};
use crate::classifier::summary::{self, WindowKind};
use crate::classifier::{self, Method};
use crate::state::store_fields::*;
use crate::state::{AppState, ClassifierStateStoreFields};
use leptos::prelude::*;

/// One row of the "Every window" list.
#[derive(Clone, PartialEq)]
struct WindowRow {
    /// The window's number, when windows do not overlap.
    number: Option<usize>,
    start: f64,
    end: f64,
    label: Option<classifier::SpeciesLabel>,
    /// The species' place in `summary::colour_order`; `None` for a class
    /// that is not a species.
    slot: Option<usize>,
    other: bool,
    /// Below the minimum confidence.
    low: bool,
    confidence: String,
}

impl WindowRow {
    /// Everything the row shows, so a row is drawn again only when it changes.
    #[allow(clippy::type_complexity)]
    fn key(
        &self,
    ) -> (
        u64,
        Option<usize>,
        Option<usize>,
        bool,
        bool,
        String,
        String,
    ) {
        (
            self.start.to_bits(),
            self.number,
            self.slot,
            self.other,
            self.low,
            self.confidence.clone(),
            self.label
                .as_ref()
                .map_or_else(String::new, |l| l.scientific.clone()),
        )
    }
}

/// The "Every window" list: each window with scores, in time order. The rows
/// are worked out in a memo and drawn by key, so a new window adds one row
/// and redraws no other.
pub(super) fn window_table(
    state: AppState,
    method: Method,
    current_file: Memo<Option<u64>>,
    listed: ReadSignal<Listed>,
) -> impl IntoView {
    let rows = Memo::new(move |_| {
        let min = classifier::min_confidence(state, method);
        let listed = listed.get();
        state.classifier.results().with(|m| {
            let Some((key, run)) = current_file
                .get()
                .map(|f| classifier::run_key(state, f, method))
                .and_then(|key| m.get(&key).map(|r| (key, r)))
            else {
                return (true, Vec::new());
            };
            // With overlapping windows the numbers change as a run adds
            // windows between others, so the column is left out.
            let numbered = !run.overlapping();
            let order = classifier::kept_order::colour_order(key, run, min);
            let rows = run
                .windows
                .iter()
                .enumerate()
                .filter(|(_, w)| listed.takes(w.start_s, w.end_s))
                .filter_map(|(i, w)| {
                    let kind = summary::window_kind(run, i, min);
                    // A window without scores (digital silence) has no row.
                    let top = *w.top.first()?;
                    let low = kind == WindowKind::Below;
                    let other = !run.label(&top).is_some_and(|l| l.is_species);
                    Some(WindowRow {
                        number: numbered.then_some(i + 1),
                        start: w.start_s,
                        end: w.end_s,
                        label: run.label(&top).cloned(),
                        slot: (!other && !low)
                            .then(|| order.iter().position(|&c| c == top.class))
                            .flatten(),
                        other,
                        low,
                        confidence: summary::confidence_text(top.confidence, min),
                    })
                })
                .collect::<Vec<_>>();
            (numbered, rows)
        })
    });
    let numbered = move || rows.with(|r| r.0);
    let row = move |r: WindowRow| {
        let (start, end, muted) = (r.start, r.end, r.other || r.low);
        let class = move || {
            let mut c = String::from("detection-row");
            if muted {
                c.push_str(" detection-row-other");
            }
            if state.call_detection.selected_window().get() == Some(start) {
                c.push_str(" selected");
            }
            c
        };
        let scientific = r
            .label
            .as_ref()
            .map(|l| l.scientific.clone())
            .unwrap_or_default();
        let flag = flag_cell(
            state,
            method,
            current_file.get_untracked(),
            r.label.as_ref(),
        );
        view! {
            <tr class=class title=scientific on:click=move |_| show_window(state, start, end)>
                {r.number.map(|n| view! { <td class="detection-col-num">{n}</td> })}
                <td>{crate::format_time::format_time_display(start, 1)}</td>
                <td class="detection-col-kind">
                    <span class="cd-name-line">{row_swatch(r.slot, r.low)}<span>{class_name(r.label.as_ref())}</span></span>
                </td>
                {flag}
                <td class="detection-col-num">{r.low.then(low_before)}{r.confidence.clone()}</td>
            </tr>
        }
    };
    view! {
        <div class="detection-list">
            <table class="detection-table">
                <thead>
                    <tr>
                        {move || numbered().then(|| view! { <th class="detection-col-num">"#"</th> })}
                        <th>"Start"</th>
                        <th>"Species"</th>
                        {flag_header(method)}
                        <th class="detection-col-num" title="Confidence">"Conf."</th>
                    </tr>
                </thead>
                <tbody>
                    <For each=move || rows.with(|r| r.1.clone()) key=WindowRow::key children=row />
                </tbody>
            </table>
        </div>
    }
}
