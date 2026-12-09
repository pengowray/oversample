//! A kept set's record in the Annotations tab, under the program's name:
//!
//! ```text
//! Call detection
//!   8 annotations
//!   Made 9 Dec 2026 · Channels 1 + 2 mixed
//!   Lowest bat frequency 16 kHz · Threshold 12 dB
//!   Threshold is now 9 dB in the Call detection tab        (amber)
//!   [Regenerate] [Settings] [Remove]
//! ```
//!
//! A set kept before records were written shows "Settings not recorded" and
//! only Remove.

use crate::kept::makers::{self, call_parts, maker_of, Maker};
use crate::kept::record::auto_value;
use crate::kept::{self, regenerate, GeneratedEntry, KeptRecord};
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
        files
            .iter()
            .find(|f| f.id == file)
            .map_or(1, |f| f.audio.channels)
    });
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

/// The "Made" line: "Made 9 Dec 2026 · Channels 1 + 2 mixed".
fn made_line(entry: &GeneratedEntry, file_channels: u32) -> Option<String> {
    let date = kept::local_date(entry.made_at()?);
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

/// The labels on the settings line, whose old values it already shows.
const ON_SUMMARY: [&str; 2] = ["Lowest bat frequency", "Threshold"];

/// The line naming the settings now different in the Call detection tab.
fn differs_line(differences: &[(&'static str, String, String)]) -> Option<String> {
    let one = |(label, old, now): &(&'static str, String, String)| {
        if ON_SUMMARY.contains(label) {
            format!("{label} {now}")
        } else {
            format!("{label} {now} (was {old})")
        }
    };
    match differences {
        [] => None,
        [(label, old, now)] => Some(if ON_SUMMARY.contains(label) {
            format!("{label} is now {now} in the Call detection tab")
        } else {
            format!("{label} is now {now} in the Call detection tab (was {old})")
        }),
        [a, b] => Some(format!(
            "Now different in the Call detection tab: {}, {}",
            one(a),
            one(b)
        )),
        more => Some(format!(
            "{} settings are different in the Call detection tab",
            more.len()
        )),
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
        move || record().and_then(|r| makers::summary(&r))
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
        let record = record.clone();
        move || {
            record().filter(regenerate::older_detector).map(|r| {
                format!(
                    "Made with detector {}. Regenerate uses {}, so the results may differ.",
                    r.id,
                    crate::dsp::call_detect::DETECTOR_ID
                )
            })
        }
    };
    let can_regenerate = {
        let availability = availability.clone();
        move || matches!(availability(), Some(Ok(())))
    };
    let regenerate_title = {
        let (n, id) = (n.clone(), id.clone());
        move || {
            let replaces = format!("Replaces the {}.", kept::annotations_text(n()));
            if maker_of(&id) == Maker::LowGain {
                format!("Run the low-gain ADC scan again. {replaces}")
            } else {
                format!(
                    "Run call detection again with the recorded settings and channels. {replaces} Settings in the Call detection tab stay as they are."
                )
            }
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
            Some(view! {
                <table class="kept-set-settings">
                    {groups.into_iter().map(|(heading, rows)| {
                        let differing = differing.clone();
                        view! {
                            {heading.map(|h| view! { <tr><th colspan="2">{h}</th></tr> })}
                            {rows.into_iter().map(|(label, value)| {
                                // Rows of the Call detection tab's settings,
                                // marked when the tab now has another value.
                                let marked = heading.is_none() && differing.contains(&label);
                                view! {
                                    <tr class:differs=marked>
                                        <td>{label}</td>
                                        <td>{value}</td>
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
        move || {
            if let Some(r) = running() {
                return view! {
                    <div class="kept-set-progress">
                        <span>{format!("Regenerating\u{2026} {:.0}%", r.done * 100.0)}</span>
                        <button class="psd-btn" on:click=move |_| regenerate::cancel()>"Cancel"</button>
                    </div>
                }
                .into_any();
            }
            let has_rows = rows().is_some_and(|g| g.iter().any(|(_, rows)| !rows.is_empty()));
            let (regen_id, toggle_id, remove_id) = (id.clone(), id.clone(), id.clone());
            let open = is_shown();
            view! {
                <div class="kept-set-actions">
                    {can_regenerate().then(|| view! {
                        <button
                            class="psd-btn kept-set-regenerate"
                            title=regenerate_title.clone()
                            on:click=move |_| regenerate::regenerate(state, regen_id.to_string())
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
            .into_any()
        }
    };

    let data_kept = id.to_string();
    move || {
        facts().is_some().then(|| {
            view! {
                <div class="kept-set" data-kept=data_kept.clone()>
                    <div class="kept-set-line kept-set-count">{count_line.clone()}</div>
                    <div class="kept-set-line kept-set-made">{made.clone()}</div>
                    {let summary = summary.clone(); move || summary().map(|s| view! { <div class="kept-set-line kept-set-summary">{s}</div> })}
                    {let differs = differs.clone(); move || differs().map(|s| view! { <div class="kept-set-line kept-set-differs">{s}</div> })}
                    {let older = older.clone(); move || older().map(|s| view! { <div class="kept-set-line">{s}</div> })}
                    {let cannot = cannot.clone(); move || cannot().map(|s| view! { <div class="kept-set-line kept-set-cannot">{s}</div> })}
                    {actions.clone()}
                    {settings_table.clone()}
                </div>
            }
        })
    }
}
