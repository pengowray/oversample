//! The list of birds that the live mic heard (`crate::birds_heard`), in the
//! Call detection tab and in the picture-in-picture box.

use crate::birds_heard::{self as heard, clock, clock_minutes, Bird};
use crate::classifier::summary::confidence_text;
use crate::components::file_sidebar::low_tag;
use crate::components::icons::Icon;
use crate::components::off_button::OffButton;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;

/// Low species listed before "Show all".
const LOW_ROWS: usize = 5;

/// What one row shows.
#[derive(Clone, PartialEq)]
struct Row {
    key: String,
    name: String,
    scientific: String,
    low: bool,
    unlikely: bool,
    /// "once", "9 times".
    times: String,
    /// "now", or "14:31:52".
    last: String,
    now: bool,
    best: String,
    sound: bool,
}

impl Row {
    fn of(state: AppState, b: &Bird, now: bool) -> Row {
        let min = crate::classifier::min_confidence(state, b.method);
        Row {
            key: b.key(),
            name: b.label.common.clone(),
            scientific: b.label.scientific.clone(),
            low: b.low,
            unlikely: b.unlikely,
            times: match b.times {
                1 => "once".to_string(),
                n => format!("{n} times"),
            },
            last: if now { "now".into() } else { clock(b.last) },
            now,
            best: confidence_text(b.best, min),
            sound: heard::has_sound(&b.key()),
        }
    }
}

/// The rows, the newest species first and the low ones last, and how many low
/// ones there are.
fn rows(state: AppState) -> Memo<(Vec<Row>, usize)> {
    let list = heard::heard();
    Memo::new(move |_| {
        let hide = state.call_detection.hide_unlikely().get();
        let live = state.sound_in();
        list.with(|h| {
            let shown = |low: bool| {
                (h.birds.iter().rev())
                    .filter(move |b| b.low == low && !(hide && b.unlikely))
                    .map(move |b| Row::of(state, b, live && h.is_now(b)))
            };
            let mut rows: Vec<Row> = shown(false).collect();
            let sure = rows.len();
            rows.extend(shown(true));
            let low = rows.len() - sure;
            (rows, low)
        })
    })
}

/// ▶ of a row: its best 3 s again, while listening too.
fn play_button(state: AppState, row: &Row) -> impl IntoView {
    let playing = heard::playing();
    let key = StoredValue::new(row.key.clone());
    let on = Memo::new(move |_| playing.with(|p| key.with_value(|k| p.as_ref() == Some(k))));
    let name = row.name.clone();
    let title = Signal::derive(move || match on.get() {
        true => "Stop".to_string(),
        false => format!("Play the sound heard as {name}"),
    });
    view! {
        <OffButton
            class="heard-play"
            title=title
            off=Signal::derive(move || crate::off::play_heard(state))
            on_press=Callback::new(move |_| key.with_value(|k| heard::play_or_stop(state, k)))
        >
            {move || if on.get() {
                view! { <Icon kind=Icon::Stop /> }.into_any()
            } else {
                view! { <Icon kind=Icon::Play /> }.into_any()
            }}
        </OffButton>
    }
}

fn row_view(state: AppState, r: Row, full: bool) -> impl IntoView {
    let play = r.sound.then(|| play_button(state, &r));
    let class = match (r.low, r.now) {
        (true, _) => "detection-row-other",
        (false, true) => "heard-now",
        (false, false) => "",
    };
    view! {
        <tr class=class title=r.scientific>
            <td class="heard-col-play">{play}</td>
            <td class="detection-col-kind">
                <span class="cd-name-line">
                    <span>{r.name}</span>
                    {r.unlikely.then(crate::components::file_sidebar::unlikely_flag)}
                    {r.low.then(low_tag)}
                </span>
            </td>
            {full.then(|| view! { <td class="detection-col-num">{r.times}</td> })}
            <td class="detection-col-num">{r.last}</td>
            {full.then(|| view! { <td class="detection-col-num">{r.best}</td> })}
        </tr>
    }
}

/// The table. `full` has every column; without it only name and time.
fn table(state: AppState, full: bool) -> impl IntoView {
    let rows = rows(state);
    let show_all = RwSignal::new(false);
    // Rows that did not change are not drawn again: a reading comes several
    // times a second.
    let shown = Memo::new(move |_| {
        rows.with(|(rows, low)| {
            let left_out = match show_all.get() {
                true => 0,
                false => low.saturating_sub(LOW_ROWS),
            };
            rows[..rows.len() - left_out].to_vec()
        })
    });
    let key = |r: &Row| (r.key.clone(), r.times.clone(), r.last.clone(), r.best.clone(), r.low, r.unlikely, r.sound);
    view! {
        <table class="detection-table cd-list heard-list">
            {full.then(|| view! {
                <thead>
                    <tr>
                        <th></th>
                        <th></th>
                        <th class="detection-col-num">"Heard"</th>
                        <th class="detection-col-num">"Last"</th>
                        <th class="detection-col-num" title="Highest confidence">"Conf."</th>
                    </tr>
                </thead>
            })}
            <tbody>
                <For each=move || shown.get() key=key children=move |r| row_view(state, r, full) />
            </tbody>
        </table>
        {move || {
            let (all, low) = rows.with(|(r, low)| (r.len(), *low));
            (low > LOW_ROWS).then(|| view! {
                <button class="detection-link-btn heard-more" on:click=move |_| show_all.update(|v| *v = !*v)>
                    {if show_all.get() { "Show fewer".to_string() } else { format!("Show all ({all})") }}
                </button>
            })
        }}
    }
}

/// "Heard since 14:26" with "Clear", and the list. Nothing before the first
/// reading of the live mic.
#[component]
pub fn HeardSection() -> impl IntoView {
    let state = expect_context::<AppState>();
    let list = heard::heard();
    let list2 = list.clone();
    let since = Memo::new(move |_| list.with(|h| h.since));
    let empty = Memo::new(move |_| list2.with(|h| h.birds.is_empty()));
    move || {
        let since = since.get()?;
        Some(view! {
            <div class="cd-section heard-section">
                <div class="cd-head">
                    <span class="cd-head-title">{format!("Heard since {}", clock_minutes(since))}</span>
                    {move || (!empty.get()).then(|| view! {
                        <button class="detection-link-btn" title="Empty the list and begin again" on:click=move |_| heard::clear()>"Clear"</button>
                    })}
                </div>
                {move || if empty.get() {
                    view! { <div class="detection-status-note cd-live-note">"No birds yet"</div> }.into_any()
                } else {
                    table(state, true).into_any()
                }}
            </div>
        })
    }
}

/// The list in the picture-in-picture box: name and time. `None` while there is
/// no bird in it.
pub fn short_list(state: AppState) -> impl Fn() -> Option<AnyView> {
    let list = heard::heard();
    let any = Memo::new(move |_| list.with(|h| !h.birds.is_empty()));
    move || any.get().then(|| table(state, false).into_any())
}
