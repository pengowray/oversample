//! The list of birds that the live mic heard for the open track
//! (`crate::birds_heard`), in the Call detection tab and in the
//! picture-in-picture box.

use crate::audio::live_recording::open_entry;
use crate::birds_heard::{self as heard, clock, clock_minutes, Bird, RowKey, Saved, Track};
use crate::classifier::summary::confidence_text;
use crate::components::file_sidebar::{hidden_birds, low_tag};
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
    key: RowKey,
    name: String,
    scientific: String,
    low: bool,
    unlikely: bool,
    /// "now", or "14:31:52".
    last: String,
    /// "14:31:52 · once", "now · 9 times".
    when: String,
    now: bool,
    best: String,
    sound: bool,
}

impl Row {
    fn of(state: AppState, track: Track, b: &Bird, now: bool) -> Row {
        let min = crate::classifier::min_confidence(state, b.method);
        let last = if now { "now".into() } else { clock(b.last) };
        let key = (track, b.key());
        Row {
            sound: heard::has_sound(&key),
            key,
            name: b.label.common.clone(),
            scientific: b.label.scientific.clone(),
            low: b.low,
            unlikely: b.unlikely,
            when: match b.times {
                1 if now => last.clone(),
                1 => format!("{last} \u{b7} once"),
                n => format!("{last} \u{b7} {n} times"),
            },
            last,
            now,
            best: confidence_text(b.best, min),
        }
    }
}

/// The open track, whose list is shown.
fn open_track(state: AppState) -> Memo<Track> {
    Memo::new(move |_| state.current_file_id_tracked())
}

/// Birds that are hidden because they are unlikely at the place. Reactive.
fn hidden(state: AppState, track: Track) -> usize {
    if !state.call_detection.hide_unlikely().get() {
        return 0;
    }
    heard::with_list(track, |h| h.birds.iter().filter(|b| b.unlikely).count()).unwrap_or(0)
}

/// The rows, the newest species first and the low ones last, and how many low
/// ones there are.
fn rows(state: AppState, track: Memo<Track>) -> Memo<(Vec<Row>, usize)> {
    Memo::new(move |_| {
        let hide = state.call_detection.hide_unlikely().get();
        let live = state.mic_shown();
        let track = track.get();
        heard::with_list(track, |h| {
            let shown = |low: bool| {
                (h.birds.iter().rev())
                    .filter(move |b| b.low == low && !(hide && b.unlikely))
                    .map(move |b| Row::of(state, track, b, live && h.is_now(b)))
            };
            let mut rows: Vec<Row> = shown(false).collect();
            let sure = rows.len();
            rows.extend(shown(true));
            let low = rows.len() - sure;
            (rows, low)
        })
        .unwrap_or_default()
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

/// "Save" of a row, which makes a recording of the sound that ▶ plays. Then
/// "Open", which opens that recording.
fn save_button(state: AppState, key: RowKey, name: String) -> impl IntoView {
    let key = StoredValue::new(key);
    let saved = Memo::new(move |_| key.with_value(heard::saved));
    move || match saved.get() {
        Saved::No => {
            let title = format!("Save the sound heard as {name} as a recording");
            let press = move |_| key.with_value(|k| heard::save(state, k));
            view! {
                <button class="detection-link-btn heard-save" title=title on:click=press>"Save"</button>
            }
            .into_any()
        }
        Saved::Saving => view! { <span class="heard-save">"Saving\u{2026}"</span> }.into_any(),
        Saved::As(file) => {
            let title = state.library.files().with_untracked(|files| {
                let file = files.iter().find(|f| f.id == file);
                file.map(|f| format!("Open {}", f.name))
            });
            let press = move |_| {
                if let Some(at) = state.file_idx_for_id(file) {
                    open_entry(&state, at);
                }
            };
            view! {
                <button class="detection-link-btn heard-save" title=title on:click=press>"Open"</button>
            }
            .into_any()
        }
    }
}

/// One row. Its button stays the same element while the bird calls: a press
/// must not be lost because the row was drawn again.
fn row_view(state: AppState, first: Row, shown: Memo<Vec<Row>>, full: bool) -> impl IntoView {
    let (key, play_row) = (first.key.clone(), first.clone());
    let row = Memo::new(move |was: Option<&Row>| {
        shown
            .with(|rows| rows.iter().find(|r| r.key == key).cloned())
            .or_else(|| was.cloned())
            .unwrap_or_else(|| first.clone())
    });
    let sound = Memo::new(move |_| row.with(|r| r.sound));
    let (name, scientific) = (play_row.name.clone(), play_row.scientific.clone());
    let save = StoredValue::new((play_row.key.clone(), play_row.name.clone()));
    let save = move || {
        sound.get().then(|| {
            let (key, name) = save.get_value();
            save_button(state, key, name)
        })
    };
    view! {
        <tr
            class:detection-row-other=move || row.with(|r| r.low)
            class:heard-now=move || row.with(|r| r.now && !r.low)
            title=scientific
        >
            <td class="heard-col-play">
                {move || sound.get().then(|| play_button(state, &play_row))}
            </td>
            <td class="detection-col-kind">
                <span class="cd-name-line">
                    <span>{name}</span>
                    {move || row.with(|r| r.unlikely).then(crate::components::file_sidebar::unlikely_flag)}
                    {move || row.with(|r| r.low).then(low_tag)}
                </span>
                // Under the name: the sidebar is about 200 px wide.
                {full.then(|| view! {
                    <span class="heard-line">
                        <span class="heard-when">{move || row.with(|r| r.when.clone())}</span>
                        {save}
                    </span>
                })}
            </td>
            <td class="detection-col-num" title="Highest confidence">
                {move || row.with(|r| r.best.clone())}
            </td>
            {(!full).then(|| view! {
                <td class="detection-col-num heard-time">{move || row.with(|r| r.last.clone())}</td>
                <td class="heard-col-save">{save}</td>
            })}
        </tr>
    }
}

/// The table: name, when, "Save" and highest confidence with `full`, else name,
/// confidence, time and "Save".
fn table(state: AppState, track: Memo<Track>, full: bool) -> impl IntoView {
    let rows = rows(state, track);
    let show_all = RwSignal::new(false);
    let shown = Memo::new(move |_| {
        rows.with(|(rows, low)| {
            let left_out = match show_all.get() {
                true => 0,
                false => low.saturating_sub(LOW_ROWS),
            };
            rows[..rows.len() - left_out].to_vec()
        })
    });
    view! {
        <table class="detection-table cd-list heard-list">
            <tbody>
                <For
                    each=move || shown.get()
                    key=|r| r.key.clone()
                    children=move |r| row_view(state, r, shown, full)
                />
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

/// "Heard since 14:26" with "Clear", and the list. Nothing for a track that got
/// no sound of the live mic, or before the first reading.
#[component]
pub fn HeardSection() -> impl IntoView {
    let state = expect_context::<AppState>();
    let track = open_track(state);
    let since = Memo::new(move |_| heard::with_list(track.get(), |h| h.since).flatten());
    let empty =
        Memo::new(move |_| heard::with_list(track.get(), |h| h.birds.is_empty()) != Some(false));
    move || {
        let since = since.get()?;
        Some(view! {
            <div class="cd-section heard-section">
                <div class="cd-head">
                    <span class="cd-head-title">{format!("Heard since {}", clock_minutes(since))}</span>
                    {move || (!empty.get()).then(|| view! {
                        <button class="detection-link-btn" title="Empty the list and begin again" on:click=move |_| heard::clear(track.get_untracked())>"Clear"</button>
                    })}
                </div>
                {move || if empty.get() {
                    view! { <div class="detection-status-note cd-live-note">"No birds yet"</div> }.into_any()
                } else {
                    table(state, track, true).into_any()
                }}
                {move || match hidden(state, track.get()) {
                    0 => None,
                    n => Some(view! { <div class="detection-status-note cd-live-note">{hidden_birds(n)}</div> }),
                }}
            </div>
        })
    }
}

/// The list in the picture-in-picture box: name and time. `None` while there is
/// no bird in it.
pub fn short_list(state: AppState) -> impl Fn() -> Option<AnyView> {
    let track = open_track(state);
    let any =
        Memo::new(move |_| heard::with_list(track.get(), |h| !h.birds.is_empty()) == Some(true));
    move || any.get().then(|| table(state, track, false).into_any())
}
