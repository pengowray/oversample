//! Settings of the classifier section that take more than one line: the
//! Step buttons, and the Location menu with "Hide birds unlikely here". Also
//! the place and month for the line of settings in force.

use super::rows::unlikely_flag;
use super::{count, event_target_checked};
use crate::classifier::my_place::{self, Locating, PlaceChoice};
use crate::classifier::{self, location, summary, Method};
use crate::components::map_pick::{point_label, MapPick};
use crate::recording_place as place;
use crate::state::store_fields::*;
use crate::state::{AppState, ClassifierStateStoreFields};
use leptos::prelude::*;

/// The Step setting: the time between the starts of windows for the next
/// Analyse, as a group of buttons like the number of Sound clusters. Saved
/// for every classifier. None for BattyBirdNET.
pub(super) fn step_row(method: Method, pick: RwSignal<summary::StepPick>) -> Option<impl IntoView> {
    let choices = summary::step_choices(method);
    if choices.is_empty() {
        return None;
    }
    let window = method.window_secs();
    let help = format!(
        "Time between the starts of windows. At 1 s a new {} window starts every second, so windows overlap. Applies to the next Analyse.",
        summary::step_text(window)
    );
    let buttons = choices
        .into_iter()
        .map(|(choice, secs)| {
            let on = move || pick.get().secs(method) == secs;
            let text = summary::step_text(secs);
            view! {
                <button
                    class=move || if on() { "psd-btn psd-btn-active" } else { "psd-btn" }
                    aria-pressed=move || on().to_string()
                    aria-label=format!("Step {text}")
                    on:click=move |_| {
                        pick.set(choice);
                        crate::settings::set_classifier_step(choice);
                    }
                >{text.clone()}</button>
            }
        })
        .collect::<Vec<_>>();
    Some(view! {
        <div class="setting-row detection-step-row" title=help>
            <span class="setting-label">"Step"</span>
            <div class="psd-btn-group" role="group" aria-label="Step">{buttons}</div>
        </div>
    })
}

/// How many of the species at or above the minimum confidence are birds
/// unlikely at the file's place and month. Reactive.
fn unlikely_species_count(state: AppState, file: u64, method: Method) -> usize {
    let min = classifier::min_confidence(state, method);
    state.classifier.results().with(|m| {
        m.get(&classifier::run_key(state, file, method)).map_or(0, |run| {
            summary::summarise(run, min)
                .species
                .iter()
                .filter(|row| {
                    run.labels
                        .get(row.class as usize)
                        .is_some_and(|l| location::unlikely_at(state, file, method, l))
                })
                .count()
        })
    })
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The month of a location-list week (1 to 48), or `None` for any month (0).
fn month_of(week: u32) -> Option<&'static str> {
    (week > 0).then(|| MONTHS[((week - 1) / 4).min(11) as usize])
}

/// The sound that the settings are for has its own place: the country and
/// the place, for the open recording when it has a GPS position. Not for the
/// live mic. Reactive.
fn own_place(state: AppState, file: Option<u64>) -> Option<(String, place::Place)> {
    if state.mic_shown() {
        return None;
    }
    let file = file?;
    state.library.files().with(|fs| {
        let f = fs.iter().find(|f| f.id == file)?;
        let own = place::file_place(f)?;
        let name = place::recording_place(f).map_or_else(
            || point_label(f64::from(own.lat), f64::from(own.lon)),
            |p| p.country,
        );
        Some((name, own))
    })
}

/// For the line of settings in force: the place and month that birds are
/// unlikely for ("Antarctica in January", "My location in June"). `None` while
/// Location is Off. Reactive.
pub(super) fn place_fact(state: AppState, method: Method, file: Option<u64>) -> Option<String> {
    if !location::applies_to(method) {
        return None;
    }
    let own = own_place(state, file);
    let (where_, week) = match own {
        Some((name, own)) if state.call_detection.use_own_place().get() => (name, own.week),
        Some(_) => return None,
        None => {
            let name = match state.classifier.place_choice().get() {
                PlaceChoice::Off => return None,
                PlaceChoice::Me => MY_LOCATION.to_string(),
                PlaceChoice::Point(lat, lon) => {
                    crate::recording_place::country_code::country_at(lat.into(), lon.into())
                        .map_or("At sea", |c| c.name)
                        .to_string()
                }
            };
            let week = if state.mic_shown() {
                my_place::of_live_sound(state)?.week
            } else {
                let file = file?;
                state.library.files().with(|fs| {
                    let f = fs.iter().find(|f| f.id == file)?;
                    Some(my_place::of_file(state, f)?.week)
                })?
            };
            (name, week)
        }
    };
    let mut fact = match month_of(week) {
        Some(m) => format!("{where_} in {m}"),
        None => format!("{where_}, any month"),
    };
    if state.call_detection.hide_unlikely().get() {
        fact.push_str(", unlikely birds hidden");
    }
    Some(fact)
}

/// Keep the location list of the current file while it has results of `method`
/// and a place. The first time downloads the Geomodel, 16 MB.
pub(super) fn keep_location_list(
    state: AppState,
    method: Method,
    current_file: Memo<Option<u64>>,
    has_results: Memo<bool>,
) {
    Effect::new(move |_| {
        if !location::applies_to(method) {
            return;
        }
        if let (Some(file), true) = (current_file.get(), has_results.get()) {
            // Tracks the place.
            if location::marks(state, file) || !location::forgotten(state, file) {
                location::update(state, file);
            }
        }
    });
}

const MY_LOCATION: &str = "My location";
const LOCATION_HELP: &str = "Birds that the BirdNET Geomodel scores below 0.01 at this place and month are marked with a flag. The place stays on this device.";

/// The Location menu and "Hide birds unlikely here", in the settings. For a
/// recording with a GPS position the menu has that and Off; for other sound
/// the choices are those of the Recordings library's Where menu that are one
/// place.
pub(super) fn place_rows(
    state: AppState,
    method: Method,
    current_file: Memo<Option<u64>>,
    has_results: Memo<bool>,
) -> Option<AnyView> {
    if !location::applies_to(method) {
        return None;
    }
    let own = Memo::new(move |_| own_place(state, current_file.get()).map(|(name, _)| name));
    let choice = move || state.classifier.place_choice().get();
    let on = Memo::new(move |_| match own.get() {
        Some(_) => state.call_detection.use_own_place().get(),
        None => choice() != PlaceChoice::Off,
    });
    let map_open = RwSignal::new(false);
    let value = move || match (own.get(), choice()) {
        (Some(_), _) if on.get() => "own",
        (Some(_), _) | (None, PlaceChoice::Off) => "off",
        (None, PlaceChoice::Me) => "me",
        (None, PlaceChoice::Point(..)) => "point",
    };
    let select = NodeRef::<leptos::html::Select>::new();
    // The menu shows the choice in use again, after "Choose on a map…" and a
    // map that was closed.
    let reset = move || {
        request_animation_frame(move || {
            if let Some(Some(el)) = select.try_get_untracked() {
                el.set_value(untrack(value));
            }
        });
    };
    let options = move || {
        if let Some(name) = own.get() {
            return view! {
                <option value="off" selected=!on.get()>"Off"</option>
                <option value="own" selected=on.get()>{format!("{name} (from the recording)")}</option>
            }
            .into_any();
        }
        let now = choice();
        let point = (state.classifier.map_point().get())
            .map(|(lat, lon)| point_label(lat.into(), lon.into()));
        let at_point = matches!(now, PlaceChoice::Point(..));
        view! {
            <option value="off" selected=now == PlaceChoice::Off>"Off"</option>
            <option value="me" selected=now == PlaceChoice::Me>{MY_LOCATION}</option>
            {point.map(|p| view! { <option value="point" selected=at_point>{p}</option> })}
            <option value="map">"Choose on a map\u{2026}"</option>
        }
        .into_any()
    };
    let on_change = move |ev| match event_target_value(&ev).as_str() {
        "own" => my_place::use_own(state, true),
        "off" if own.with_untracked(Option::is_some) => my_place::use_own(state, false),
        "off" => my_place::choose(state, PlaceChoice::Off),
        "me" => my_place::choose(state, PlaceChoice::Me),
        "point" => {
            if let Some((lat, lon)) = state.classifier.map_point().get_untracked() {
                my_place::choose(state, PlaceChoice::Point(lat, lon));
            }
        }
        "map" => {
            map_open.set(true);
            reset();
        }
        _ => {}
    };
    let locating = move || state.classifier.locating().get();
    let note = move || {
        if own.with(Option::is_some) || choice() != PlaceChoice::Me {
            return None;
        }
        match locating() {
            Locating::Idle => None,
            Locating::Waiting => Some(
                view! { <div class="setting-row detection-status-note">"Getting location\u{2026}"</div> }
                    .into_any(),
            ),
            Locating::Failed(why) => Some(
                view! {
                    <div class="setting-row setting-error" role="alert">
                        <span>{why}</span>
                        <button class="detection-link-btn" on:click=move |_| my_place::locate(state)>"Try again"</button>
                    </div>
                }
                .into_any(),
            ),
        }
    };
    // Beside the checkbox, so that nothing moves when it changes: how many of
    // the listed species are unlikely.
    let marked = move || {
        let Some(file) = current_file.get().filter(|_| on.get() && has_results.get()) else {
            return String::new();
        };
        if state.mic_shown() || !location::marks(state, file) {
            return String::new();
        }
        let checking = state
            .classifier
            .occurrence()
            .with(|m| m.get(&file).is_none_or(|o| o.scores.is_none()));
        if checking {
            "Checking\u{2026}".to_string()
        } else {
            count(
                unlikely_species_count(state, file, method),
                "species",
                "species",
            )
        }
    };
    Some(
        view! {
            <div class="setting-row cd-location-row" title=LOCATION_HELP>
                <label class="setting-label" for="cd-location">"Location"</label>
                <select
                    id="cd-location"
                    class="setting-select"
                    node_ref=select
                    prop:value=value
                    on:change=on_change
                >{options}</select>
            </div>
            {note}
            // Off has nothing to hide.
            {move || on.get().then(|| view! {
                <div class="setting-row detection-annotate-row">
                    <label class="setting-label">
                        <input
                            type="checkbox"
                            prop:checked=move || state.call_detection.hide_unlikely().get()
                            on:change=move |ev| my_place::set_hide(state, event_target_checked(&ev))
                        />
                        " Hide birds unlikely here"
                        {unlikely_flag()}
                    </label>
                    <span class="setting-value detection-marked-count">{marked}</span>
                </div>
            })}
            // In a portal on <body>, as the Latent space dialog: on phones the
            // sidebar is narrower than the map.
            {move || map_open.get().then(|| {
                let initial = match untrack(choice) {
                    PlaceChoice::Point(lat, lon) => Some((f64::from(lat), f64::from(lon))),
                    PlaceChoice::Me => state
                        .classifier
                        .device_position()
                        .get_untracked()
                        .map(|(lat, lon)| (f64::from(lat), f64::from(lon))),
                    PlaceChoice::Off => None,
                };
                view! {
                    <leptos::portal::Portal>
                        <MapPick
                            initial=initial
                            km=None
                            on_pick=move |(lat, lon): (f64, f64)| {
                                map_open.set(false);
                                my_place::choose(state, PlaceChoice::Point(lat as f32, lon as f32));
                                reset();
                            }
                            on_cancel=move |_| {
                                map_open.set(false);
                                reset();
                            }
                        />
                    </leptos::portal::Portal>
                }
            })}
        }
        .into_any(),
    )
}
