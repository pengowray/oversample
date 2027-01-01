//! "Call measurements" sidebar tab: the figures and the name of a call, what
//! a row of calls has in common, the bat book species with figures like it,
//! and a list of the calls in the part chosen in the bar above
//! (`crate::region`).

use crate::bat_book::auto_resolve::{country_region, find_species, get_scientific_name};
use crate::bat_book::call_sketch::{self, CallSketch};
use crate::bat_book::types::BatBookRegion;
use crate::call_figures::book::{self, Figure, Fit};
use crate::call_figures::{self, csv, index_shown, text, Compared, Listed, ShownCall};
use crate::canvas::call_marks::{CallPoint, TYPICAL_COLOR};
use crate::components::bat_book_menu::region_text;
use crate::components::off_button::OffButton;
use crate::dsp::call_shape::sequence::{counted, Phase, Sequence, Spread};
use crate::dsp::call_shape::{CallFigures, CallsOfPart, MarkedSound, Which};
use crate::dsp::pulse_find::PulseBand;
use crate::format_time::format_time_range_short;
use crate::format_units::khz_range;
use crate::kept::measured;
use crate::measure::{follow, Wanted};
use crate::off::{self, Off};
use crate::overlays::SettingsPlace;
use crate::pip::focus::Bands;
use crate::region::{self, pulses, tabs, Kind, Part};
use crate::state::store_fields::*;
use crate::state::{AppState, LayerPanel, RightSidebarTab};
use crate::web_util::at_reading_pace;
use leptos::prelude::*;
use std::sync::Arc;

/// The longest part that is measured as one sound when no call is found in it.
const LONGEST_MARKED_S: f64 = 0.5;
/// Rows of the call list before "Show all".
const FIRST_CALLS: usize = 100;
/// Species before "Show all".
const FIRST_SPECIES: usize = 6;
/// The typical calls in the book are of bats. Lower sounds are not compared.
const LOWEST_BAT_HZ: f32 = 8_000.0;
/// Fewer values than this have no range worth showing.
const LEAST_FOR_RANGE: usize = 4;

/// The calls that are listed, with the part they are from.
#[derive(Clone)]
struct List {
    part: Part,
    calls: Arc<Vec<CallFigures>>,
    /// How many sounds are no bat calls and no echoes, listed or not.
    others: usize,
    /// The part was measured as one sound, because no call was found in it.
    is_marked: bool,
}

/// A selection also takes calls whose peak is a little outside it.
fn within((lo, hi): (f64, f64)) -> (f64, f64) {
    (lo * 0.97, hi * 1.03)
}

/// The band of a marked sound: the part's own, when it has one.
fn marked_band(part: &Part, searched: PulseBand) -> PulseBand {
    match part.band {
        Some((lo, hi)) => PulseBand {
            lo_hz: (lo as f32).max(200.0),
            hi_hz: (hi as f32).min(part.sound.key.rate as f32 / 2.0),
        },
        None => searched,
    }
}

/// A row of the first table.
struct Row {
    name: &'static str,
    about: &'static str,
    point: Option<CallPoint>,
    /// In the bat book too.
    figure: Option<Figure>,
    /// Of one call, in the row's unit. `None`: it has none.
    value: fn(&CallFigures) -> Option<f64>,
    write: fn(f64) -> String,
}

fn khz_text(khz: f64) -> String {
    text::khz(khz * 1000.0)
}

fn whole(v: f64) -> String {
    format!("{v:.0}")
}

static ROWS: [Row; 8] = [
    Row {
        name: "Length, ms",
        about: "From where the call rises to 25 dB below its loudest moment, or out of the noise, \
                to where it falls there again.",
        point: None,
        figure: Some(Figure::Length),
        value: |c| Figure::Length.of(c),
        write: text::ms,
    },
    Row {
        name: "Peak, kHz",
        about: "The strongest frequency.",
        point: None,
        figure: Some(Figure::Peak),
        value: |c| Figure::Peak.of(c),
        write: khz_text,
    },
    Row {
        name: "Start, kHz",
        about: "The frequency at the start of the call.",
        point: Some(CallPoint::Start),
        figure: Some(Figure::Start),
        value: |c| Figure::Start.of(c),
        write: khz_text,
    },
    Row {
        name: "Knee, kHz",
        about: "Where a steep sweep turns into a flatter one. Not every call has a knee.",
        point: Some(CallPoint::Knee),
        figure: None,
        value: |c| Some(f64::from(c.sweep.as_ref()?.knee?.hz) / 1000.0),
        write: khz_text,
    },
    Row {
        name: "Characteristic, kHz",
        about: "The characteristic frequency (Fc): the frequency of the flattest part of the \
                call's second half.",
        point: Some(CallPoint::Characteristic),
        figure: Some(Figure::Characteristic),
        value: |c| Figure::Characteristic.of(c),
        write: khz_text,
    },
    Row {
        name: "End, kHz",
        about: "The frequency at the end of the call.",
        point: Some(CallPoint::End),
        figure: Some(Figure::End),
        value: |c| Figure::End.of(c),
        write: khz_text,
    },
    Row {
        name: "Sweep, kHz/ms",
        about: "The mean change in frequency from start to end. It is negative when the \
                frequency falls.",
        point: None,
        figure: None,
        value: |c| Some(f64::from(c.sweep.as_ref()?.rate)),
        write: text::rate,
    },
    Row {
        name: "Above noise, dB",
        about: "How much louder the call's loudest moment is than the noise beside the call. \
                In a quiet call, noise hides the start and the end, and the length is too short.",
        point: None,
        figure: None,
        value: |c| Some(f64::from(c.over_noise_db)),
        write: whole,
    },
];

/// The shape that a point has on the spectrogram.
fn point_mark(point: CallPoint) -> impl IntoView {
    view! {
        <svg class="cf-point" viewBox="0 0 10 10" aria-hidden="true">
            <path d=point.svg_path() />
        </svg>
    }
}

/// A call against the typical ranges of one species: a row for each figure
/// that the book has.
fn comparison(call: &CallFigures, f: &Fit) -> impl IntoView {
    let rows = ROWS.iter().filter_map(|r| {
        let figure = r.figure?;
        let range = figure.range(f.call)?;
        let typical = range.label()?;
        // Some species have one value in the book and no range.
        let typical = match (range.min, range.max) {
            (Some(_), Some(_)) => typical,
            _ => format!("about {typical}"),
        };
        let own = figure.of(call)?;
        let fits = figure.fits(own, f.call)?;
        Some(view! {
            <tr>
                <th scope="row">{r.name}</th>
                <td class="voice-num cf-book">{typical}</td>
                <td class="voice-num" class:cf-outside=!fits>
                    {(r.write)(own)}
                    {(!fits).then(|| view! { <span class="cf-range">"outside"</span> })}
                </td>
            </tr>
        })
    });
    view! {
        <table class="voice-table cf-figures cf-compare">
            <thead>
                <tr class="voice-subhead">
                    <td></td>
                    <th scope="col" class="voice-num">"Typical"</th>
                    <th scope="col" class="voice-num">"This call"</th>
                </tr>
            </thead>
            <tbody>
                {rows.collect_view()}
            </tbody>
        </table>
    }
}

/// The calls whose figures are compared with each other: without echoes and
/// other sounds beside bat calls, and without clicks unless there is nothing
/// else.
fn alike(calls: &[CallFigures]) -> Vec<&CallFigures> {
    let own = calls.iter().zip(counted(calls));
    let own: Vec<&CallFigures> = own.filter_map(|(c, counts)| counts.then_some(c)).collect();
    let sweeps: Vec<&CallFigures> = own.iter().copied().filter(|c| c.sweep.is_some()).collect();
    if sweeps.is_empty() {
        own
    } else {
        sweeps
    }
}

/// "44.1–49.0", for the middle half of the calls.
fn range_text(s: &Spread, write: fn(f64) -> String) -> String {
    let (from, to) = (write(s.from), write(s.to));
    if from == to {
        from
    } else {
        format!("{from} to {to}")
    }
}

/// The harmonics, such as "1st measured" and "3rd −18 dB".
fn harmonics_text(c: &CallFigures) -> Option<Vec<String>> {
    let s = c.sweep.as_ref()?;
    let measured = s.harmonic?;
    let each = s.harmonics.iter().map(|h| {
        let db = format!("{:+.0}", h.db).replace('-', "\u{2212}");
        format!("{} {db}\u{a0}dB", ordinal(h.number))
    });
    let measured = format!("{} measured", ordinal(measured));
    Some(std::iter::once(measured).chain(each).collect())
}

fn ordinal(n: u8) -> String {
    match n {
        1 => "1st".into(),
        2 => "2nd".into(),
        3 => "3rd".into(),
        n => format!("{n}th"),
    }
}

/// From the first to the last call of each feeding buzz, seconds.
fn buzzes(calls: &[CallFigures], row: &Sequence) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::new();
    let mut before = false;
    let each = calls.iter().zip(&row.phases).zip(&row.counted);
    for ((c, p), _) in each.filter(|(_, counts)| **counts) {
        let is_buzz = *p == Some(Phase::Buzz);
        match out.last_mut().filter(|_| before) {
            Some(last) if is_buzz => last.1 = c.end_s,
            _ if is_buzz => out.push((c.start_s, c.end_s)),
            _ => {}
        }
        before = is_buzz;
    }
    out
}

/// The bat book species that the open recording is labelled with. Tracked.
fn labelled(state: AppState) -> Option<&'static CallSketch> {
    let index = state.library.current_index().get()?;
    state.library.files().with(|files| {
        let file = files.get(index)?;
        let name = get_scientific_name(file)?;
        let species = find_species(&name, country_region(file))?;
        call_sketch::for_species(&species.id)
    })
}

#[component]
pub(crate) fn CallFiguresPanel() -> impl IntoView {
    let state = expect_context::<AppState>();
    call_figures::tab_opened(state);
    let is_open = Memo::new(move |_| call_figures::open_sound(state).is_some());

    let part =
        Memo::new(move |_| region::shown_part(state, tabs::needs(RightSidebarTab::CallFigures)?));
    let sound = Memo::new(move |_| part.with(|p| p.as_ref().map(|p| p.sound.clone())));
    let settings = Memo::new(move |_| call_figures::settings(state, &sound.get()?));
    Effect::new(move |_| {
        if let Some(sound) = sound.get() {
            call_figures::find_settings(state, &sound);
        }
    });
    let found = follow::<CallsOfPart>(state, move || {
        let part = part.get()?;
        Some(Wanted {
            settings: settings.get()?,
            join: Which {
                within: part.band.map(within),
                others: state.call_figures.others().get(),
            },
            part,
        })
    })
    .in_part_bar(state);
    // A sound that the user marked, in which no call is found, is measured as
    // it is.
    let marked = follow::<MarkedSound>(state, move || {
        let part = part.get()?;
        let is_marked = matches!(part.kind, Kind::Selection | Kind::Annotation);
        if !is_marked || part.len_secs() > LONGEST_MARKED_S {
            return None;
        }
        let nothing_found = found.shown.with(|f| {
            f.as_ref()
                .is_some_and(|f| f.complete && f.part == part && f.out.calls.is_empty())
        });
        nothing_found.then(|| Wanted {
            settings: marked_band(
                &part,
                pulses::band_of(state, Bands::tracked(state), part.sound.key.rate),
            ),
            join: (),
            part,
        })
    });

    let newest = move || -> Option<List> {
        let f = found.shown.get()?;
        if f.out.calls.is_empty() {
            let one = marked.shown.with(|m| {
                let m = m.as_ref().filter(|m| m.part == f.part)?;
                m.out.clone()
            });
            if let Some(call) = one {
                return Some(List {
                    part: f.part.clone(),
                    calls: Arc::new(vec![call]),
                    others: 0,
                    is_marked: true,
                });
            }
        }
        Some(List {
            part: f.part.clone(),
            calls: Arc::new(f.out.calls.clone()),
            others: f.out.others,
            is_marked: false,
        })
    };
    let list = at_reading_pace(newest, move |shown, newest| match (shown, newest) {
        (Some(a), Some(b)) => {
            let same = a.part.kind == b.part.kind && a.part.sound == b.part.sound;
            same && state.playback.is_playing().get()
        }
        _ => false,
    });
    Effect::new(move |_| {
        let list = list.get();
        // Kept when the tab is closed, so that the marks stay.
        let without_bats = list.as_ref().filter(|l| l.others > 0);
        let without_bats = without_bats
            .filter(|l| !l.calls.iter().any(CallFigures::is_bat_call))
            .map(|l| l.part.sound.id());
        if state.call_figures.without_bats().get_untracked() != without_bats {
            state.call_figures.without_bats().set(without_bats);
        }
        state.call_figures.listed().set(list.map(|l| Listed {
            sound: l.part.sound.id(),
            calls: l.calls,
        }));
    });

    let index = Memo::new(move |_| {
        list.with(|l| {
            let l = l.as_ref()?;
            let chosen = state.call_figures.chosen().get();
            let chosen = chosen.filter(|c| c.sound == l.part.sound.id());
            index_shown(&l.calls, chosen.map(|c| c.start_s))
        })
    });
    let call = move || -> Option<CallFigures> {
        let i = index.get()?;
        list.with(|l| l.as_ref()?.calls.get(i).cloned())
    };

    // The bat book.
    let file = Memo::new(move |_| part.with(|p| p.as_ref().and_then(|p| p.sound.key.file)));
    let own_species = Memo::new(move |_| labelled(state).map(|s| s.id.as_str()));
    let compared = Memo::new(move |_| {
        let chosen = state.call_figures.species().get();
        let chosen = chosen.filter(|c| c.file == file.get());
        chosen.map_or_else(|| own_species.get(), |c| c.species)
    });
    let region_species = Memo::new_with_compare(
        move |_| book::species_of(state.bat_book.region().get()),
        |a, b| match (a, b) {
            (Some(a), Some(b)) => a.len() != b.len() || !a.iter().zip(b).all(|(a, b)| a.id == b.id),
            _ => true,
        },
    );
    let is_bat = |c: &CallFigures| c.sweep.is_some() && c.peak_hz >= LOWEST_BAT_HZ;
    let fit_shown = move || -> Option<Fit> {
        let call = call().filter(is_bat)?;
        book::fit(&call, call_sketch::for_species(compared.get()?)?)
    };

    Effect::new(move |_| {
        let sound = list.with(|l| l.as_ref().map(|l| l.part.sound.id()));
        let shown = sound.zip(call()).map(|(sound, call)| {
            let typical = fit_shown().and_then(|f| book::place(&call, f.name(), f.call));
            Arc::new(ShownCall {
                sound,
                call,
                typical,
            })
        });
        state.call_figures.shown().set(shown);
    });
    on_cleanup(move || {
        let _ = state.call_figures.shown().try_set(None);
        let _ = state.call_figures.listed().try_set(None);
    });

    let show_call = move |i: usize| {
        let Some((sound, call)) = list.with_untracked(|l| {
            let l = l.as_ref()?;
            Some((l.part.sound.id(), l.calls.get(i)?.clone()))
        }) else {
            return;
        };
        call_figures::choose(state, &sound, &call);
        region::step::show(
            state,
            &region::Item {
                start_s: call.start_s,
                end_s: call.end_s,
                band: None,
            },
        );
    };

    let no_bats = move || {
        let has_others_only = list.with(|l| {
            l.as_ref()
                .is_some_and(|l| l.others > 0 && !l.calls.iter().any(CallFigures::is_bat_call))
        });
        has_others_only.then(|| {
            view! { <div class="voice-hint cf-note">"No bat calls found. Other sounds are listed."</div> }
        })
    };

    // Above the table: the call's name, and which of the calls it is.
    let heading = move || {
        let (n, is_marked, counts) = list.with(|l| {
            l.as_ref().map_or((0, false, true), |l| {
                let counts = index.get().and_then(|i| counted(&l.calls).get(i).copied());
                (l.calls.len(), l.is_marked, counts.unwrap_or(true))
            })
        });
        let Some((i, c)) = index.get().zip(call()) else {
            return ().into_any();
        };
        let step = move |to: Option<usize>, label: &'static str, sign: &'static str| {
            let to = to.filter(|&t| t < n);
            view! {
                <button
                    class="cf-step"
                    class:disabled=to.is_none()
                    title=label
                    aria-label=label
                    aria-disabled=to.is_none().to_string()
                    on:click=move |_| {
                        if let Some(to) = to {
                            show_call(to);
                        }
                    }
                >
                    {sign}
                </button>
            }
        };
        view! {
            <div class="cf-heading">
                <div class="cf-name">
                    {text::name(&c)}
                </div>
                {(n > 1).then(|| view! {
                    <div class="cf-steps">
                        {step(i.checked_sub(1), "Previous call", "\u{2039}")}
                        <span>{format!("{} of {n}", i + 1)}</span>
                        {step(Some(i + 1), "Next call", "\u{203a}")}
                    </div>
                })}
            </div>
            <div class="cf-meaning">{text::meaning(&c)}</div>
            {(!counts).then(|| view! {
                <div class="voice-hint cf-note">"Left out of the medians and the sequence."</div>
            })}
            {is_marked.then(|| view! {
                <div class="voice-hint cf-note">
                    "No separate call found. The whole selection is measured as one sound."
                </div>
            })}
            {c.ends_in_noise.then(|| view! {
                <div class="voice-hint cf-note">
                    "Noise hides the start or end, so the call is longer than shown."
                </div>
            })}
        }
        .into_any()
    };

    let figures = move || {
        let Some(c) = call() else {
            return ().into_any();
        };
        let calls = list
            .with(|l| l.as_ref().map(|l| l.calls.clone()))
            .unwrap_or_default();
        let group = alike(&calls);
        let several = group.len() > 1;
        let rows = ROWS.iter().map(|r| {
            let name = r.name;
            let about = r.about;
            let own = (r.value)(&c).map(r.write);
            let spread = several
                .then(|| Spread::of(group.iter().filter_map(|c| (r.value)(c))))
                .map(|s| {
                    s.map(|s| {
                        let range = (group.len() >= LEAST_FOR_RANGE).then(|| range_text(&s, r.write));
                        ((r.write)(s.median), range)
                    })
                });
            let explained = format!("{name}: {about}");
            let (first, rest) = name.split_at(name.find(' ').unwrap_or(name.len()));
            view! {
                <tr
                    title=about
                    on:click=move |ev: web_sys::MouseEvent| off::explain(state, &ev, explained.clone())
                >
                    <th scope="row">
                        <button class="voice-name">
                            // The mark stays on the first word's line.
                            <span class="cf-first">{r.point.map(point_mark)}{first}</span>
                            {rest}
                        </button>
                    </th>
                    {match own {
                        Some(v) => view! { <td class="voice-num">{v}</td> }.into_any(),
                        None => view! { <td class="voice-num voice-missing">"none"</td> }.into_any(),
                    }}
                    {spread.map(|s| view! {
                        <td class="voice-num cf-all">
                            {s.map(|(median, range)| view! {
                                {median}
                                {range.map(|r| view! { <span class="cf-range">{r}</span> })}
                            })}
                        </td>
                    })}
                </tr>
            }
        });
        let n = group.len();
        view! {
            <table class="voice-table cf-figures">
                <thead>
                    <tr class="voice-subhead">
                        <td></td>
                        <th scope="col" class="voice-num">"This call"</th>
                        {several.then(|| view! {
                            <th
                                scope="col"
                                class="voice-num"
                                title="The median. Under it: the range of the middle half of the calls"
                            >
                                {format!("Median of {n}")}
                            </th>
                        })}
                    </tr>
                </thead>
                <tbody>{rows.collect_view()}</tbody>
            </table>
            {harmonics_text(&c).map(|h| view! {
                <table class="voice-table">
                    <tbody>
                        <tr title="The figures are of the measured harmonic. The others have their level against it.">
                            <th scope="row">"Harmonics"</th>
                            <td class="voice-num">
                                {h.into_iter().map(|h| view! { <div>{h}</div> }).collect_view()}
                            </td>
                        </tr>
                    </tbody>
                </table>
            })}
        }
        .into_any()
    };

    // What the calls have in common as a row of calls.
    let sequence = move || {
        let calls = list
            .with(|l| l.as_ref().map(|l| l.calls.clone()))
            .unwrap_or_default();
        let row = Sequence::of(&calls);
        let gaps = Spread::of(row.intervals.iter().flatten().map(|s| s * 1000.0))?;
        let share = row.duty_cycle?;
        let buzzes = buzzes(&calls, &row);
        let counted = row.counted.iter().filter(|c| **c).count();
        let range = (counted > LEAST_FOR_RANGE).then(|| range_text(&gaps, text::ms));
        let buzz_text = match buzzes.as_slice() {
            [] => None,
            [(from, to)] => Some(format_time_range_short(*from, *to)),
            all => Some(format!("{} found", all.len())),
        };
        Some(view! {
            <table class="voice-table cf-sequence">
                <thead>
                    <tr class="voice-subhead">
                        <th scope="colgroup" colspan="2">"Sequence"</th>
                    </tr>
                </thead>
                <tbody>
                    <tr title="The median time from the start of a call to the start of the next one. Longer gaps than 0.6 s are left out.">
                        <th scope="row">"Interval, ms"</th>
                        <td class="voice-num cf-all">
                            {text::ms(gaps.median)}
                            {range.map(|r| view! { <span class="cf-range">{r}</span> })}
                        </td>
                    </tr>
                    <tr title="1 second divided by the median interval.">
                        <th scope="row">"Calls per second"</th>
                        <td class="voice-num">{format!("{:.1}", 1000.0 / gaps.median)}</td>
                    </tr>
                    <tr title="The duty cycle: the share of the time that the calls take up.">
                        <th scope="row">"Duty cycle"</th>
                        <td class="voice-num">{format!("{:.0}%", share * 100.0)}</td>
                    </tr>
                    <tr title="Very quick, short calls after calls that come closer and closer together: the bat is catching an insect.">
                        <th scope="row">"Feeding buzz"</th>
                        {match buzz_text {
                            Some(t) => view! { <td class="voice-num">{t}</td> }.into_any(),
                            None => view! { <td class="voice-num voice-missing">"not found"</td> }.into_any(),
                        }}
                    </tr>
                </tbody>
            </table>
        })
    };

    let all_species = RwSignal::new(false);
    let species = move || {
        let call = call().filter(is_bat)?;
        let mut fits = region_species.with(|s| book::ranked(&call, s));
        // The recording's own species comes first, also when it is in no list
        // of the region.
        let own = own_species.get().and_then(call_sketch::for_species);
        let own = own.and_then(|s| book::fit(&call, s));
        if let Some(own) = &own {
            fits.retain(|f| f.species.id != own.species.id);
        }
        let close = fits.iter().filter(|f| f.is_close()).count();
        let total = fits.len();
        let shown = match all_species.get() {
            true => total,
            false => close.min(FIRST_SPECIES),
        };
        // With the region of the recording, the right species is among the
        // first 5 about twice as often (`research/call-figures/rank.py`).
        let (region, from) = match state.bat_book.region().get() {
            BatBookRegion::Global => ("Worldwide. Choose a region".to_string(), None),
            _ => region_text(state),
        };
        let place = SettingsPlace::Menu(LayerPanel::BatBook);
        let row = |f: Fit, is_own: bool| {
            let id = f.species.id.as_str();
            let against = call.clone();
            let fit = f.clone();
            let is_on = move || compared.get() == Some(id);
            view! {
                <button
                    class="cf-species"
                    class:selected=is_on
                    aria-expanded=move || is_on().to_string()
                    title=format!("{}: compare with this species", f.species.scientific_name)
                    on:click=move |_| {
                        let species = (!untrack(is_on)).then_some(id);
                        state.call_figures.species().set(Some(Compared {
                            file: file.get_untracked(),
                            species,
                        }));
                    }
                >
                    <span class="cf-species-name">
                        {f.name()}
                        {is_own.then(|| view! { <span class="cf-own">" (recording\u{2019}s label)"</span> })}
                    </span>
                </button>
                {move || is_on().then(|| comparison(&against, &fit))}
            }
        };
        let none = own.is_none() && shown == 0;
        Some(view! {
            <div class="cf-section">
                <div class="cf-section-head">
                    <span title="Compared by length, peak, start, characteristic and end frequency">
                        "Bat species with similar calls, closest first"
                    </span>
                </div>
                <button
                    class="cf-link cf-more"
                    title=from
                    on:click=move |ev: web_sys::MouseEvent| {
                        ev.stop_propagation();
                        place.open(state);
                    }
                >
                    {region}
                </button>
                <div class="voice-hint cf-note">
                    "Many species have similar calls. This does not identify the bat."
                </div>
                {own.map(|f| row(f, true))}
                {none.then(|| view! { <div class="voice-hint cf-note">"No species has a similar call."</div> })}
                {fits.into_iter().take(shown).map(|f| row(f, false)).collect_view()}
                {(total > close.min(FIRST_SPECIES)).then(|| view! {
                    <button class="cf-link cf-more" on:click=move |_| all_species.update(|a| *a = !*a)>
                        {move || if all_species.get() {
                            "Show fewer".to_string()
                        } else {
                            format!("Show all {total}")
                        }}
                    </button>
                })}
            </div>
        })
    };

    let all_calls = RwSignal::new(false);
    let calls = move || {
        let l = list.get().filter(|l| !l.calls.is_empty() && !l.is_marked)?;
        let n = l.calls.len();
        let Sequence {
            phases, counted, ..
        } = Sequence::of(&l.calls);
        let most = if all_calls.get() { n } else { FIRST_CALLS };
        let precision = if l.part.len_secs() < 10.0 { 3 } else { 2 };
        let rows: Vec<_> = (0..n.min(most))
            .map(|i| {
                let c = &l.calls[i];
                let phase = phases[i].map(|p| match p {
                    Phase::Approach => " approach",
                    Phase::Buzz => " buzz",
                });
                view! {
                    <tr
                        class="detection-row"
                        class:selected=move || index.get() == Some(i)
                        class:cf-quiet=!counted[i]
                        on:click=move |_| show_call(i)
                    >
                        <td class="detection-col-num">{i + 1}</td>
                        <td class="detection-col-num">
                            {crate::format_time::format_time_display(c.start_s, precision)}
                        </td>
                        <td class="detection-col-kind">
                            {text::name(c)}
                            {phase.map(|p| view! { <span class="cf-phase">{p}</span> })}
                        </td>
                        <td class="detection-col-num">{text::khz(f64::from(c.peak_hz))}</td>
                        <td class="detection-col-num">{text::ms(c.length_ms())}</td>
                    </tr>
                }
            })
            .collect();
        Some(view! {
            <div class="cf-section">
                <table class="detection-table cf-list">
                    <thead>
                        <tr>
                            <th scope="col" class="detection-col-num">"#"</th>
                            <th scope="col" class="detection-col-num">"Start"</th>
                            <th scope="col">"Name"</th>
                            <th scope="col" class="detection-col-num">"Peak, kHz"</th>
                            <th scope="col" class="detection-col-num">"ms"</th>
                        </tr>
                    </thead>
                    <tbody>{rows}</tbody>
                </table>
                {(n > most).then(|| view! {
                    <button class="cf-link cf-more" on:click=move |_| all_calls.set(true)>
                        {format!("Show all {n}")}
                    </button>
                })}
            </div>
        })
    };

    let others = move || {
        // Without a bat call they are all there is to list.
        let n = list.with(|l| {
            let l = l.as_ref();
            let l = l.filter(|l| l.calls.iter().any(CallFigures::is_bat_call));
            l.map_or(0, |l| l.others)
        });
        let on = state.call_figures.others();
        (n > 0).then(|| {
            let sounds = if n == 1 { "sound" } else { "sounds" };
            view! {
                <div
                    class="cf-others"
                    title="Tones, noise and other sounds that are probably not bat calls"
                >
                    <span>
                        {move || {
                            let state = if on.get() { "included" } else { "left out" };
                            format!("{n} other {sounds} {state}")
                        }}
                    </span>
                    <button class="cf-link" on:click=move |_| on.update(|o| *o = !*o)>
                        {move || if on.get() { "Hide" } else { "Show" }}
                    </button>
                </div>
            }
        })
    };

    let nothing = move || {
        let is_empty = list.with(|l| l.as_ref().is_some_and(|l| l.calls.is_empty()));
        let is_done = found.shown.with(|f| f.as_ref().is_some_and(|f| f.complete));
        let rate = sound.with(|s| s.as_ref().map(|s| s.key.rate))?;
        let (lo, hi) = settings.get()?.range_hz(rate)?;
        (is_empty && is_done && !found.is_old()).then(|| {
            let range = khz_range(lo as i64, hi as i64, 1);
            view! { <div class="voice-message">{format!("No calls or clicks found in {range}.")}</div> }
        })
    };

    let nothing_to_save = move || -> Option<Off> {
        found.shown.with(|f| match f {
            Some(f) if !f.complete || found.is_old() => Some(off::not_all_measured(state)),
            Some(f) if f.out.calls.is_empty() => Some(Off::NoCallFigures),
            Some(_) => None,
            None => Some(off::not_all_measured(state)),
        })
    };
    let save_off = Signal::derive(nothing_to_save);
    let keep_title = Signal::derive(move || {
        let shown = found.shown.get();
        shown
            .and_then(|f| measured::replaces_note(state, &f))
            .unwrap_or_else(|| {
                "Add an annotation with the name and figures of each call".to_string()
            })
    });
    let keep = Callback::new(move |_| {
        if untrack(nothing_to_save).is_none() {
            if let Some(f) = found.shown.get_untracked() {
                measured::keep_shown(state, &f, &());
            }
        }
    });
    let save_csv = Callback::new(move |_| {
        if untrack(nothing_to_save).is_some() {
            return;
        }
        let Some(f) = found.shown.get_untracked() else {
            return;
        };
        let file = f.part.sound.key.file;
        let name = state.library.files().with_untracked(|files| {
            let file = files.iter().find(|x| Some(x.id) == file);
            file.map_or_else(|| "recording".to_string(), |x| x.name.clone())
        });
        let table = csv::table(&name, &f.out.calls);
        crate::audio::export::save_export_bytes(
            &state,
            table.into_bytes(),
            csv::file_name(&name),
            crate::audio::export::Exported::Csv,
        );
    });

    // Without a recording, the bar above says why there is nothing here.
    view! {
        <Show when=move || is_open.get()>
            <div
                class="sidebar-panel cf-panel"
                style=format!("--cf-typical: {TYPICAL_COLOR}")
            >
                <crate::components::overlay_row::OverlayRow
                    overlay=crate::overlays::Overlay::CallFigures
                    label="Show on spectrogram"
                    no_settings=true
                />
                <div class="part-result" class:old=move || found.is_old()>
                    {nothing}
                    {no_bats}
                    {heading}
                    {figures}
                    {sequence}
                    {species}
                    {calls}
                    {others}
                </div>
                <div class="voice-actions cf-actions">
                    <OffButton
                        class="analysis-full-btn"
                        title=keep_title
                        off=save_off
                        on_press=keep
                    >"Keep as annotations"</OffButton>
                    <OffButton
                        class="analysis-full-btn"
                        title="Save a table with all figures of each call"
                        off=save_off
                        on_press=save_csv
                    >"Save CSV"</OffButton>
                </div>
            </div>
        </Show>
    }
}
