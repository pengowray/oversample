//! A kept set's heading in the Annotations tab, and its record under it:
//!
//! ```text
//! Call detection                              (with a part's times: "· 6s–12s")
//!   8 annotations
//!   Made 9 Dec 2026, 14:32 · Channels 1 + 2 mixed
//!   Lowest bat frequency 16 kHz · Threshold 12 dB
//!   Threshold is now 9 dB in the Call detection tab        (amber)
//!   [Regenerate] [Settings] [Remove]
//! ```
//!
//! A set kept before records were written shows "Settings not recorded" and
//! only Remove.
//!
//! Nothing moves while a set is being regenerated: its progress and Cancel
//! are laid over lines and buttons that keep their places, hidden, and so is
//! the line that the other sets show.

use crate::classifier::method_info::MethodFacts;
use crate::format_time::{format_time_range, format_time_range_short};
use crate::kept::makers::{self, call_parts, maker_of, Maker};
use crate::kept::record::auto_value;
use crate::kept::regenerate::Using;
use crate::kept::{self, regenerate, GeneratedEntry, KeptRecord};
use crate::part_of;
use crate::region::Kind;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use std::sync::Arc;

/// What the Annotations tab knows of one set.
#[derive(Clone, Debug, PartialEq)]
struct SetFacts {
    file: u64,
    count: usize,
    entry: Option<GeneratedEntry>,
    channels: u32,
}

fn facts(state: AppState, id: &str) -> Option<SetFacts> {
    let file = state.current_file_id_tracked()?;
    let channels = state.library.files().with(|files| {
        let file = files.iter().find(|f| f.id == file)?;
        Some(file.audio.channels)
    })?;
    state.annotations.store().with(|s| {
        let set = s.get(file)?;
        let count = set
            .annotations
            .iter()
            .filter(|a| auto_value(a).as_deref() == Some(id))
            .count();
        Some(SetFacts {
            file,
            count,
            entry: set.generated.record_for(id, &set.annotations).cloned(),
            channels,
        })
    })
}

/// The part of the recording that the set tagged `auto=<id>` is of, as its
/// heading has it, and the heading's tooltip with the exact times. The times
/// are at `rate`, the recording's sample rate now, as those of the annotations
/// are (a time expansion correction changes it). `None` for a set of the whole
/// recording, except of a program whose sets of the whole and of parts can be
/// kept together.
fn part_of_title(id: &str, rate: u32) -> Option<(String, Option<String>)> {
    match part_of::split_id(id).1 {
        Some(part) => {
            let (from, to) = part_of::secs(part, rate);
            Some((
                format_time_range_short(from, to),
                Some(format!(
                    "Part of the recording: {}",
                    format_time_range(from, to, 3)
                )),
            ))
        }
        None => matches!(maker_of(id), Maker::Measured(_))
            .then(|| (Kind::WholeFile.label().to_string(), None)),
    }
}

/// The heading of the set tagged `auto=<id>`: `name`, its program's, and the
/// part it is of ("Birds and bats · 7.25s–10.56s").
#[component]
pub fn KeptSetTitle(name: String, id: String) -> impl IntoView {
    let state = expect_context::<AppState>();
    let id: Arc<str> = id.into();
    let part = Arc::new(move || {
        let file = state.current_file_id_tracked()?;
        let rate = state.library.files().with(|files| {
            let file = files.iter().find(|f| f.id == file)?;
            Some(file.audio.sample_rate)
        })?;
        part_of_title(&id, rate)
    });
    let tooltip = {
        let part = part.clone();
        move || part()?.1
    };
    view! {
        <div class="annotation-subgroup-title" title=tooltip>
            {name}
            {move || part().map(|(times, _)| view! {
                // The line may end with the dot, not begin with it.
                "\u{a0}\u{b7} "<span class="kept-set-part">{times}</span>
            })}
        </div>
    }
}

/// The "Made" line: "Made 9 Dec 2026, 14:32 · Channels 1 + 2 mixed".
fn made_line(entry: &GeneratedEntry, file_channels: u32) -> Option<String> {
    let date = kept::local_date_time(entry.made_at()?, ", ");
    let channels = match entry {
        GeneratedEntry::Record(r) => r
            .channels_read()
            .filter(|c| file_channels > 1 || c.channels != [1])
            .and_then(|c| makers::channels_text(&c)),
        GeneratedEntry::Unreadable(_) => None,
    };
    Some(match channels {
        Some(c) => format!("Made {date} \u{00B7} {c}"),
        None => format!("Made {date}"),
    })
}

/// The hover text of a Regenerate button while another set is being
/// regenerated.
const OTHER_RUNNING: &str = "Another set is being regenerated. Wait for it to finish, or cancel it.";

/// The line in place of the "Made" line, over a disabled Regenerate button,
/// while another set is being regenerated.
const OTHER_RUNNING_LINE: &str = "Another set is being regenerated.";

/// The labels on the settings line, whose old values it already shows.
const ON_SUMMARY: [&str; 2] = ["Lowest bat frequency", "Threshold"];

/// The line naming the settings now different in the Call detection tab.
fn differs_line(differences: &[(&'static str, String, String)]) -> Option<String> {
    match differences {
        [] => None,
        [(label, old, now)] => Some(if ON_SUMMARY.contains(label) {
            format!("{label} is now {now} in the Call detection tab")
        } else {
            format!("{label} is now {now} in the Call detection tab (was {old})")
        }),
        [(a, _, a_now), (b, _, b_now)] => Some(format!(
            "{a} is now {a_now} and {b} {b_now} in the Call detection tab"
        )),
        more => Some(format!(
            "{} settings are now different in the Call detection tab",
            more.len()
        )),
    }
}

/// The labels of the two Regenerate buttons of a detector set whose
/// settings differ from the Call detection tab's: with this set's settings,
/// and with the tab's. One differing setting is named by its two values
/// ("Regenerate with 16 kHz", "Regenerate with 20 kHz"); more than one
/// gives "Regenerate as before" and "Regenerate with new settings" (the
/// owner's wording, 2026-12-10).
fn regenerate_labels(differences: &[(&'static str, String, String)]) -> (String, String) {
    match differences {
        [(_, old, now)] => (
            format!("Regenerate with {old}"),
            format!("Regenerate with {now}"),
        ),
        _ => (
            "Regenerate as before".to_string(),
            "Regenerate with new settings".to_string(),
        ),
    }
}

/// The settings of the in-built detector that now differ from `record`'s.
/// Reactive.
fn differences(state: AppState, record: &KeptRecord) -> Vec<(&'static str, String, String)> {
    if maker_of(&record.id) != Maker::Calls {
        return Vec::new();
    }
    let Some((recorded, _)) = call_parts(record) else {
        return Vec::new();
    };
    makers::call_differences(&recorded, &state.call_detection_params())
}

/// False for the second click of a double click. Cancel is in Regenerate's
/// place, so that click would undo what the first one did.
fn first_click(ev: &web_sys::MouseEvent) -> bool {
    ev.detail() < 2
}

/// Sets whose settings list is open, by `auto` value. Kept outside the
/// component: the Annotations tab builds its groups again whenever an
/// annotation changes.
fn shown() -> ArcRwSignal<std::collections::HashSet<String>> {
    thread_local! {
        static SHOWN: ArcRwSignal<std::collections::HashSet<String>> = ArcRwSignal::new(Default::default());
    }
    SHOWN.with(Clone::clone)
}

/// The record of the set tagged `auto=<id>` in the current file, with its
/// buttons.
///
/// Nothing here is a signal or memo of its own: the Annotations tab builds
/// its groups again, and this with them, whenever an annotation changes, and
/// a memo read by a closure of the old build would already be disposed.
#[component]
pub fn KeptSet(id: String) -> impl IntoView {
    let state = expect_context::<AppState>();
    let id: Arc<str> = id.into();
    let facts = {
        let id = id.clone();
        move || facts(state, &id)
    };
    let record = {
        let facts = facts.clone();
        move || match facts()?.entry? {
            GeneratedEntry::Record(r) => Some(r),
            GeneratedEntry::Unreadable(_) => None,
        }
    };
    let differences = {
        let record = record.clone();
        move || record().map(|r| differences(state, &r)).unwrap_or_default()
    };
    let availability = {
        let (facts, record) = (facts.clone(), record.clone());
        move || {
            let file = facts()?.file;
            record().map(|r| regenerate::availability(state, file, &r))
        }
    };
    let running = {
        let (facts, id) = (facts.clone(), id.clone());
        move || {
            let file = facts().map(|f| f.file);
            regenerate::running().filter(|r| Some(r.file) == file && *r.id == *id)
        }
    };
    let rows = {
        let record = record.clone();
        move || record().and_then(|r| makers::all_rows(&r))
    };
    let is_shown = {
        let id = id.clone();
        move || shown().with(|s| s.contains(&*id))
    };
    let n = {
        let facts = facts.clone();
        move || facts().map_or(0, |f| f.count)
    };

    let count_line = {
        let n = n.clone();
        move || kept::annotations_text(n())
    };
    let made = {
        let facts = facts.clone();
        move || {
            let f = facts()?;
            Some(match &f.entry {
                Some(e) => made_line(e, f.channels)
                    .unwrap_or_else(|| "Made on an unknown date".to_string()),
                None => "Settings not recorded".to_string(),
            })
        }
    };
    let summary = {
        let record = record.clone();
        move || makers::summary(&record()?)
    };
    let differs = {
        let differences = differences.clone();
        move || differs_line(&differences())
    };
    let cannot = {
        let availability = availability.clone();
        move || availability().and_then(|a| a.err().flatten())
    };
    let older = {
        let (record, availability) = (record.clone(), availability.clone());
        move || {
            // Only beside a Regenerate that can be pressed.
            matches!(availability(), Some(Ok(())))
                .then(|| record().and_then(|r| regenerate::may_differ(&r)))
                .flatten()
        }
    };
    let can_regenerate = {
        let availability = availability.clone();
        move || matches!(availability(), Some(Ok(())))
    };
    let regenerate_title = {
        let (n, id) = (n.clone(), id.clone());
        move || {
            let these = kept::annotations_text(n());
            let again = match part_of::split_id(&id) {
                (_, Some(_)) => "again on the same part",
                (_, None) => "again",
            };
            match maker_of(&id) {
                Maker::LowGain => {
                    return format!("Run the low-gain ADC scan again, and replace the {these}.")
                }
                Maker::Measured(_) => {
                    return format!(
                        "Measure the same part again with these settings and channels, and replace the {these}."
                    )
                }
                Maker::BirdsAndBats => {
                    return format!(
                        "Run every step of Birds and bats {again} with this set's settings and channels, and replace its {these}. Results in the Call detection tab are not changed."
                    )
                }
                Maker::Classifier(m) => {
                    return format!(
                        "Run {} {again} with this set's settings and channels, and replace its {these}. Results in the Call detection tab are not changed.",
                        m.info().name
                    )
                }
                _ => {}
            }
            {
                format!(
                    "Run call detection again with this set's settings and channels, and replace the {these}. The Call detection tab's settings stay as they are."
                )
            }
        }
    };
    let tab_title = {
        let n = n.clone();
        move || {
            format!(
                "Run call detection again with the Call detection tab's settings and this set's channels, and replace the {}.",
                kept::annotations_text(n())
            )
        }
    };
    // Another set of this file, or of another file, is being regenerated:
    // one at a time.
    let other_running = {
        let (facts, id) = (facts.clone(), id.clone());
        move || {
            let file = facts().map(|f| f.file);
            regenerate::running().is_some_and(|r| !(Some(r.file) == file && *r.id == *id))
        }
    };
    let tips = {
        let record = record.clone();
        move || -> Vec<(&'static str, String)> {
            let Some(r) = record() else {
                return Vec::new();
            };
            match maker_of(&r.id) {
                Maker::Calls => call_parts(&r).map(|(p, _)| makers::call_tips(&p)),
                Maker::BirdsAndBats => makers::read::<makers::CombinedSettings>(&r.settings)
                    .and_then(|s| s.calls)
                    .map(|p| makers::call_tips(&p)),
                _ => None,
            }
            .unwrap_or_default()
        }
    };
    let remove_title = {
        let (n, record) = (n.clone(), record.clone());
        move || {
            if record().is_some() {
                format!(
                    "Remove the {} and the settings recorded with them",
                    kept::annotations_text(n())
                )
            } else {
                format!("Remove the {}", kept::annotations_text(n()))
            }
        }
    };

    let settings_table = {
        let (is_shown, rows, differences) = (is_shown.clone(), rows.clone(), differences.clone());
        move || {
            if !is_shown() {
                return None;
            }
            let groups = rows()?;
            let differing: Vec<&'static str> = differences().iter().map(|x| x.0).collect();
            let tips = tips();
            // Rows without a heading after a group with one are the whole
            // set's (Birds and bats' Include noise, the sample rate): a rule
            // keeps them apart from that group.
            let mut after_heading = false;
            Some(view! {
                <table class="kept-set-settings">
                    {groups.into_iter().map(|(heading, rows)| {
                        let differing = differing.clone();
                        let tips = tips.clone();
                        let ruled = heading.is_none() && after_heading;
                        after_heading = heading.is_some();
                        view! {
                            {heading.map(|h| view! { <tr><th colspan="2">{h}</th></tr> })}
                            {rows.into_iter().enumerate().map(|(i, (label, value))| {
                                let ruled = ruled && i == 0;
                                // Rows of the Call detection tab's settings,
                                // marked when the tab now has another value.
                                let marked = heading.is_none() && differing.contains(&label);
                                let tip = tips.iter().find(|t| t.0 == label).map(|t| t.1.clone());
                                // All of a value cut short with "…".
                                let whole = value.clone();
                                view! {
                                    <tr class:differs=marked class:kept-set-ruled=ruled>
                                        <td title=tip>{label}</td>
                                        <td title=whole>{value}</td>
                                    </tr>
                                }
                            }).collect::<Vec<_>>()}
                        }
                    }).collect::<Vec<_>>()}
                </table>
            })
        }
    };

    let actions = {
        let id = id.clone();
        let (differences, can_regenerate, other_running, regenerate_title) = (
            differences.clone(),
            can_regenerate.clone(),
            other_running.clone(),
            regenerate_title.clone(),
        );
        move || {
            let has_rows = rows().is_some_and(|g| g.iter().any(|(_, rows)| !rows.is_empty()));
            let (regen_id, toggle_id, remove_id) = (id.clone(), id.clone(), id.clone());
            let open = is_shown();
            // With settings that differ, the two Regenerate buttons are
            // under the line that names them instead.
            let regenerate_here = can_regenerate() && differences().is_empty();
            let busy = other_running();
            let title = if busy {
                OTHER_RUNNING.to_string()
            } else {
                regenerate_title()
            };
            view! {
                <div class="kept-set-actions">
                    {regenerate_here.then(|| view! {
                        <button
                            class="psd-btn kept-set-regenerate"
                            class:psd-btn-disabled=busy
                            title=title
                            disabled=busy
                            on:click=move |ev| if first_click(&ev) {
                                regenerate::regenerate(state, regen_id.to_string(), Using::Saved)
                            }
                        >"Regenerate"</button>
                    })}
                    {has_rows.then(|| view! {
                        <button
                            class="psd-btn kept-set-all"
                            class:psd-btn-active=open
                            aria-expanded=open.to_string()
                            on:click=move |_| shown().update(|s| {
                                if !s.remove(&*toggle_id) {
                                    s.insert(toggle_id.to_string());
                                }
                            })
                        >"Settings"</button>
                    })}
                    <button
                        class="psd-btn kept-set-remove"
                        title=remove_title.clone()
                        on:click=move |_| kept::remove_set(state, &remove_id)
                    >"Remove"</button>
                </div>
            }
        }
    };

    // Regenerate with this set's settings or with the tab's, under the line
    // that names the difference; only when the settings differ.
    let choice = {
        let (id, differences, can_regenerate, regenerate_title, other_running) = (
            id.clone(),
            differences.clone(),
            can_regenerate.clone(),
            regenerate_title.clone(),
            other_running.clone(),
        );
        move || {
            let d = differences();
            if d.is_empty() || !can_regenerate() {
                return None;
            }
            let (saved_label, tab_label) = regenerate_labels(&d);
            let (saved_id, tab_id) = (id.clone(), id.clone());
            let busy = other_running();
            let (saved_title, tab_title) = if busy {
                (OTHER_RUNNING.to_string(), OTHER_RUNNING.to_string())
            } else {
                (regenerate_title(), tab_title())
            };
            Some(view! {
                <div class="kept-set-actions kept-set-choice">
                    <button
                        class="psd-btn kept-set-regenerate"
                        class:psd-btn-disabled=busy
                        title=saved_title
                        disabled=busy
                        on:click=move |ev| if first_click(&ev) {
                            regenerate::regenerate(state, saved_id.to_string(), Using::Saved)
                        }
                    >{saved_label}</button>
                    <button
                        class="psd-btn kept-set-regenerate-tab"
                        class:psd-btn-disabled=busy
                        title=tab_title
                        disabled=busy
                        on:click=move |ev| if first_click(&ev) {
                            regenerate::regenerate(state, tab_id.to_string(), Using::Tab)
                        }
                    >{tab_label}</button>
                </div>
            })
        }
    };

    let is_running = {
        let running = running.clone();
        move || running().is_some()
    };
    let waiting = move || other_running() && can_regenerate();
    let data_kept = id.to_string();
    move || {
        facts().is_some().then(|| {
            view! {
                <div
                    class="kept-set"
                    class:regenerating=is_running.clone()
                    class:waiting=waiting.clone()
                    data-kept=data_kept.clone()
                >
                    <div class="kept-set-line kept-set-count">{count_line.clone()}</div>
                    <div class="kept-set-facts">
                        <div class="kept-set-line kept-set-made">{made.clone()}</div>
                        {let summary = summary.clone(); move || summary().map(|s| view! { <div class="kept-set-line kept-set-summary">{s}</div> })}
                        {let running = running.clone(); move || running().map(|r| view! {
                            <div class="kept-set-line kept-set-progress">{r.line()}</div>
                        })}
                        {let waiting = waiting.clone(); move || waiting().then(|| view! {
                            <div class="kept-set-line kept-set-waiting">{OTHER_RUNNING_LINE}</div>
                        })}
                    </div>
                    {let differs = differs.clone(); move || differs().map(|s| view! { <div class="kept-set-line kept-set-differs">{s}</div> })}
                    {choice.clone()}
                    {let older = older.clone(); move || older().map(|s| view! { <div class="kept-set-line">{s}</div> })}
                    {let cannot = cannot.clone(); move || cannot().map(|s| view! { <div class="kept-set-line kept-set-cannot">{s}</div> })}
                    <div class="kept-set-buttons">
                        {actions.clone()}
                        {let is_running = is_running.clone(); move || is_running().then(|| view! {
                            <div class="kept-set-actions">
                                <button
                                    class="psd-btn kept-set-cancel"
                                    on:click=move |ev| if first_click(&ev) { regenerate::cancel() }
                                >"Cancel"</button>
                            </div>
                        })}
                    </div>
                    {settings_table.clone()}
                </div>
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{differs_line, part_of_title, regenerate_labels};

    #[test]
    fn the_heading_has_the_part() {
        let title = |id: &str, rate| part_of_title(id, rate).unwrap();
        let id = "birdnet@480000-1113600";
        let (times, tooltip) = title(id, 48_000);
        assert_eq!(times, "10.0s\u{2013}23.2s");
        assert_eq!(
            tooltip.unwrap(),
            "Part of the recording: 10.000s\u{2013}23.200s"
        );
        // After a correction for time expansion: the same samples, and the
        // times that the annotations then have.
        assert_eq!(title(id, 480_000).0, "1.00s\u{2013}2.32s");
        assert_eq!(title("birds-and-bats@288000-576000", 48_000).0, "6s\u{2013}12s");
        assert_eq!(part_of_title("birdnet", 48_000), None);
        // A whole recording's peaks can be beside those of its parts.
        let peaks = crate::kept::measured::PROGRAMS[0].id;
        assert_eq!(title(peaks, 48_000), ("Whole file".to_string(), None));
    }

    fn d(label: &'static str, old: &str, now: &str) -> (&'static str, String, String) {
        (label, old.to_string(), now.to_string())
    }

    #[test]
    fn one_difference_is_named_with_its_values() {
        let one = [d("Lowest bat frequency", "16\u{a0}kHz", "20\u{a0}kHz")];
        assert_eq!(
            differs_line(&one).unwrap(),
            "Lowest bat frequency is now 20\u{a0}kHz in the Call detection tab"
        );
        assert_eq!(
            regenerate_labels(&one),
            (
                "Regenerate with 16\u{a0}kHz".to_string(),
                "Regenerate with 20\u{a0}kHz".to_string()
            )
        );
        // A setting the line above does not show keeps its old value.
        let gap = [d("Min duration", "1\u{a0}ms", "2\u{a0}ms")];
        assert_eq!(
            differs_line(&gap).unwrap(),
            "Min duration is now 2\u{a0}ms in the Call detection tab (was 1\u{a0}ms)"
        );
    }

    #[test]
    fn more_differences_name_where_the_settings_are() {
        let two = [
            d("Lowest bat frequency", "16\u{a0}kHz", "20\u{a0}kHz"),
            d("Threshold", "12\u{a0}dB", "13\u{a0}dB"),
        ];
        assert_eq!(
            differs_line(&two).unwrap(),
            "Lowest bat frequency is now 20\u{a0}kHz and Threshold 13\u{a0}dB in the Call detection tab"
        );
        let three = [
            two[0].clone(),
            two[1].clone(),
            d("Min duration", "1\u{a0}ms", "2\u{a0}ms"),
        ];
        assert_eq!(
            differs_line(&three).unwrap(),
            "3 settings are now different in the Call detection tab"
        );
        for many in [&two[..], &three[..]] {
            assert_eq!(
                regenerate_labels(many),
                (
                    "Regenerate as before".to_string(),
                    "Regenerate with new settings".to_string()
                )
            );
        }
        assert_eq!(differs_line(&[]), None);
    }
}
