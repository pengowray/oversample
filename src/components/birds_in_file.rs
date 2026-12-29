//! The Birds heard box for a file: the species that an Analyse found in it, each
//! with a button to play the 3 s where it is surest, highest confidence first. For a
//! track with the live mic's sound the box has `components::birds_heard` instead.

use crate::audio::live_recording::open_entry;
use crate::audio::playback;
use crate::classifier::strips::display_name;
use crate::classifier::summary::{self, confidence_text};
use crate::classifier::{self, location, ClassifierRun, Method, MethodFacts, SpeciesLabel};
use crate::components::file_sidebar::{
    analyse_file, hidden_birds, low_tag, mb, run_error, run_text, unlikely_flag,
};
use crate::components::icons::Icon;
use crate::components::off_button::OffButton;
use crate::format_time::format_time_display;
use crate::live_embedding::birds_model;
use crate::off;
use crate::state::store_fields::*;
use crate::state::{AppState, ClassifierStateStoreFields, PlayingItem, Selection};
use leptos::prelude::*;

/// Low species listed before "Show all".
const LOW_ROWS: usize = 5;

/// One species of the list.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    label: SpeciesLabel,
    /// Every match is below the minimum confidence.
    low: bool,
    best: f32,
    /// The window where it is surest (seconds).
    start_s: f64,
    end_s: f64,
}

/// The species in `run`, those from the minimum confidence `min` first. How many
/// are low is the second value.
fn rows_of(run: &ClassifierRun, min: f32) -> (Vec<Row>, usize) {
    let found = summary::summarise(run, min);
    let row = |s: &summary::SpeciesRow, low: bool| {
        let label = run.labels.get(s.class as usize)?;
        let w = run.windows.get(s.best_window)?;
        (label.is_species && !label.is_sound).then(|| Row {
            label: label.clone(),
            low,
            best: s.best,
            start_s: w.start_s,
            end_s: w.end_s,
        })
    };
    let mut rows: Vec<Row> = found.species.iter().filter_map(|s| row(s, false)).collect();
    let sure = rows.len();
    rows.extend(found.low.iter().filter_map(|s| row(s, true)));
    let low = rows.len() - sure;
    for part in [0..sure, sure..rows.len()] {
        rows[part].sort_by(|a, b| b.best.total_cmp(&a.best));
    }
    (rows, low)
}

/// The method whose results are listed: that of the Call detection tab when it
/// names birds and has results, or another one with results. Reactive.
fn method_with_results(state: AppState, file: u64) -> Option<Method> {
    let picked = state.call_detection.method().get().classifier();
    let order = [Method::BirdNetV3, Method::BirdNet, Method::Perch];
    let named = picked.filter(|m| m.info().live_model.is_some());
    named.into_iter().chain(order).find(|&method| {
        let key = classifier::run_key(state, file, method);
        (state.classifier.results()).with(|m| m.get(&key).is_some_and(|r| !r.windows.is_empty()))
    })
}

/// The method that Analyse uses here. Reactive.
fn method_to_run(state: AppState) -> Method {
    let picked = state.call_detection.method().get().classifier();
    let named = picked.filter(|m| m.info().live_model.is_some());
    named.unwrap_or_else(|| birds_model(state).method)
}

/// The list of `file`, or what to do to get one.
pub fn birds_in_file(state: AppState, file: u64) -> impl IntoView {
    classifier::refresh_downloads(state);
    let method = Memo::new(move |_| method_with_results(state, file));
    let rows = Memo::new(move |_| {
        let method = method.get()?;
        let key = classifier::run_key(state, file, method);
        let min = classifier::min_confidence(state, method);
        let found = (state.classifier.results()).with(|m| m.get(&key).map(|r| rows_of(r, min)));
        found.map(|(rows, low)| (method, min, rows, low))
    });
    let whole = Memo::new(move |_| {
        method.get().is_some_and(|method| {
            let key = classifier::run_key(state, file, method);
            (state.classifier.results()).with(|m| m.get(&key).is_some_and(|r| r.whole_file))
        })
    });
    let running = Memo::new(move |_| run_text(state, file));
    let show_all = RwSignal::new(false);
    move || match rows.get() {
        Some((method, min, rows, low)) if !rows.is_empty() => {
            let hide = state.call_detection.hide_unlikely().get();
            let marks = location::marks(state, file);
            let unlikely = |r: &Row| marks && location::unlikely_at(state, file, method, &r.label);
            let hidden = rows.iter().filter(|r| hide && unlikely(r)).count();
            let all = rows.len() - hidden;
            let left_out = match show_all.get() {
                true => 0,
                false => low.saturating_sub(LOW_ROWS),
            };
            let shown = rows[..rows.len() - left_out].iter();
            let shown: Vec<_> = (shown.map(|r| (r, unlikely(r))))
                .filter(|(_, unlikely)| !(hide && *unlikely))
                .map(|(r, unlikely)| row_view(state, r.clone(), min, unlikely))
                .collect();
            view! {
                <table class="detection-table cd-list heard-list"><tbody>{shown}</tbody></table>
                {(low > LOW_ROWS).then(|| view! {
                    <button class="detection-link-btn heard-more" on:click=move |_| show_all.update(|v| *v = !*v)>
                        {if show_all.get_untracked() { "Show fewer".to_string() } else { format!("Show all ({all})") }}
                    </button>
                })}
                {(hidden > 0).then(|| view! { <div class="heard-note">{hidden_birds(hidden)}</div> })}
                {move || match running.get() {
                    Some(text) => Some(view! { <div class="heard-note">{text}</div> }.into_any()),
                    None if whole.get() => None,
                    None => Some(view! {
                        <div class="heard-note">
                            {run_error(state, file).unwrap_or("Only a part is analysed.".to_string())}
                            " "
                            {analyse_button(state, file, "detection-link-btn", "Analyse all of it")}
                        </div>
                    }.into_any()),
                }}
            }
            .into_any()
        }
        _ => view! { <div class="pip-empty">{move || instead(state, file, running, whole)}</div> }
            .into_any(),
    }
}

/// What the box says while it has no species to list.
fn instead(
    state: AppState,
    file: u64,
    running: Memo<Option<String>>,
    whole: Memo<bool>,
) -> AnyView {
    if let Some(text) = running.get() {
        return view! { <span>{text}</span> }.into_any();
    }
    if whole.get() {
        return view! { <span>"No birds found in this file"</span> }.into_any();
    }
    view! {
        {match run_error(state, file) {
            Some(error) => view! { <span class="detection-error">{error}</span> }.into_any(),
            None => view! { <span>"Analyse this file to list its birds"</span> }.into_any(),
        }}
        {analyse_button(state, file, "psd-btn", "Analyse")}
        {state.sound_in().then(|| {
            let show = move |_| {
                if let Some(at) = state.live_index_untracked() {
                    open_entry(&state, at);
                }
            };
            view! { <button class="detection-link-btn" on:click=show>"Show live mic"</button> }
        })}
    }
    .into_any()
}

/// Analyse, for all of `file`. Its text is `text`, with the size of what it has to
/// download.
fn analyse_button(
    state: AppState,
    file: u64,
    class: &'static str,
    text: &'static str,
) -> impl IntoView {
    let missing = Memo::new(move |_| {
        let choice = crate::live_embedding::model_for(method_to_run(state)).choice;
        let files = classifier::run_files(state, file, choice);
        state.classifier.downloads().with(|d| {
            let here = |id| matches!(d.get(id), Some(classifier::DownloadStatus::Downloaded));
            (files.iter().filter(|f| !here(f.id)).map(|f| f.size)).sum::<u64>()
        })
    });
    view! {
        <OffButton
            class=class
            off=Signal::derive(move || off::analyse(state))
            on_press=Callback::new(move |_| {
                analyse_file(state, file, untrack(|| method_to_run(state)));
            })
        >
            {move || match missing.get() {
                0 => text.to_string(),
                bytes => format!("Download and analyse ({})", mb(bytes)),
            }}
        </OffButton>
    }
}

fn row_view(state: AppState, row: Row, min: f32, unlikely: bool) -> impl IntoView {
    let name = display_name(&row.label);
    let at = format_time_display(row.start_s, 0);
    let (low, best) = (row.low, confidence_text(row.best, min));
    view! {
        <tr class:detection-row-other=low title=row.label.scientific.clone()>
            <td class="heard-col-play">{play_button(state, &row, name.clone())}</td>
            <td class="detection-col-kind">
                <span class="cd-name-line">
                    <span>{name}</span>
                    {unlikely.then(unlikely_flag)}
                    {low.then(low_tag)}
                </span>
            </td>
            <td class="detection-col-num" title="Highest confidence">{best}</td>
            <td class="detection-col-num heard-time" title="Where the confidence is highest">{at}</td>
        </tr>
    }
}

/// ▶ of a row: the window where the species is surest.
fn play_button(state: AppState, row: &Row, name: String) -> impl IntoView {
    let bird = StoredValue::new(row.label.scientific.clone());
    let playing = Memo::new(move |_| {
        state.playback.is_playing().get()
            && (state.playback.item()).with(|i| {
                let playing = i.as_ref().and_then(|i| i.bird.as_ref());
                bird.with_value(|b| playing == Some(b))
            })
    });
    let window = Selection {
        time_start: row.start_s,
        time_end: row.end_s,
        freq_low: None,
        freq_high: None,
    };
    let title = Signal::derive(move || match playing.get() {
        true => "Stop".to_string(),
        false => format!("Play the sound heard as {name}"),
    });
    view! {
        <OffButton
            class="heard-play"
            title=title
            off=Signal::derive(move || off::play(state, playing.get()))
            on_press=Callback::new(move |_| {
                if playing.get_untracked() {
                    playback::stop(&state);
                    return;
                }
                let item = PlayingItem {
                    annotation: None,
                    bird: Some(bird.get_value()),
                    setting: None,
                };
                playback::play_item(&state, window, item);
            })
        >
            {move || if playing.get() {
                view! { <Icon kind=Icon::Stop /> }.into_any()
            } else {
                view! { <Icon kind=Icon::Play /> }.into_any()
            }}
        </OffButton>
    }
}
