//! The calls in the Calls tab, with the in-built detector: what they have in
//! common, the bat book species with figures like the chosen one's, and the list
//! of the calls in the part chosen in the bar above (`crate::region`). The
//! chosen call's figures are under its row.

use crate::bat_book::call_sketch::{self, Form, Range};
use crate::bat_book::data::get_manifest;
use crate::bat_book::types::BatBookRegion;
use crate::call_figures::book::{self, Against, Candidate, Figure, Fit};
use crate::call_figures::link::{self, Medians, Names, OpenCall};
use crate::call_figures::{
    self, csv, index_shown, text, ComparedCall, Listed, Pointed, PointedAt, ShownCall,
};
use crate::canvas::call_marks::{CallPoint, Measured, TYPICAL_COLOR};
use crate::components::accuracy_note::accuracy_note;
use crate::components::bat_book_menu::{follow_calls, region_name, region_text};
use crate::components::file_sidebar::call_detection_panel::kind_tooltip;
use crate::components::off_button::OffButton;
use crate::components::species_panel::open_species_text;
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
use crate::state::{ActiveFocus, AppState, LayerPanel, Selection};
use crate::web_util::{at_reading_pace, next_frame};
use leptos::prelude::*;
use leptos::task::spawn_local;
use std::sync::Arc;

/// The longest part that is measured as one sound when no call is found in it.
const LONGEST_MARKED_S: f64 = 0.5;
/// Rows of the call list before "Show all".
const FIRST_CALLS: usize = 100;
/// Species before "Show all", beside the one that the metadata names.
const FIRST_SPECIES: usize = 3;
/// Of [`ROWS`], those that the list and the short table of medians have.
const IN_LIST: usize = 2;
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

/// A figure of a call.
struct Row {
    name: &'static str,
    about: &'static str,
    /// What is shown on the spectrogram while the pointer is on the row.
    on: Measured,
    /// In the bat book too.
    figure: Option<Figure>,
    /// Of one call, in the row's unit. `None`: it has none.
    value: fn(&CallFigures) -> Option<f64>,
    write: fn(f64) -> String,
}

impl Row {
    fn point(&self) -> Option<CallPoint> {
        match self.on {
            Measured::Point(point) => Some(point),
            _ => None,
        }
    }
}

/// Shows a figure of a call on the spectrogram, or none.
pub(crate) type Point = Callback<Option<(Arc<CallFigures>, Measured)>>;

/// What the pointer is on in the medians, shown on the spectrogram.
#[derive(Clone, Copy, PartialEq)]
struct MedianAt {
    of: MedianOf,
    /// The group of calls. `None`: all of them.
    group: Option<usize>,
}

#[derive(Clone, Copy, PartialEq)]
enum MedianOf {
    Figure(usize),
    Intervals,
    Buzzes,
}

/// Of [`ROWS`], the peak frequency.
const PEAK_ROW: usize = 1;
const SWEEP_ROW: usize = 6;

impl MedianAt {
    fn marks(self, calls: &[CallFigures]) -> Option<PointedAt> {
        let row = Sequence::of(calls);
        let is_in = |i: usize| match self.group {
            Some(g) => row.groups.of[i] == Some(g),
            None => row.counted[i],
        };
        let times = |each: Vec<(f64, f64, String)>| {
            let own = calls.iter().enumerate().filter(|(i, _)| is_in(*i));
            let under_hz = own.map(|(_, c)| c.lo_hz).reduce(f32::min)?;
            Some(PointedAt::Times { each, under_hz })
        };
        match self.of {
            MedianOf::Figure(i) => {
                let figure = &ROWS[i];
                let group: Vec<&CallFigures> = alike(calls)
                    .into_iter()
                    .filter(|(k, _)| is_in(*k))
                    .map(|(_, c)| c)
                    .collect();
                // Groups have no median together.
                let is_one = self.group.is_some() || row.groups.count == 1;
                let is_hz = matches!(figure.on, Measured::Peak | Measured::Point(_));
                let values = group.iter().filter_map(|c| (figure.value)(c));
                let has_range = group.len() >= LEAST_FOR_RANGE;
                let usual = Spread::of(values).filter(|_| is_hz && is_one);
                Some(PointedAt::Calls {
                    median_khz: usual.map(|u| u.median),
                    usual_khz: usual.filter(|_| has_range).map(|u| (u.from, u.to)),
                    calls: group.into_iter().cloned().collect(),
                    figure: figure.on,
                })
            }
            MedianOf::Intervals => {
                let gaps = calls.iter().enumerate().zip(&row.intervals);
                let each = gaps.filter(|((i, _), _)| is_in(*i));
                let each = each.filter_map(|((_, c), gap)| {
                    let gap = (*gap)?;
                    let text = format!("{}\u{a0}ms", text::ms(gap * 1000.0));
                    Some((c.start_s - gap, c.start_s, text))
                });
                times(each.collect())
            }
            MedianOf::Buzzes => {
                let all = (0..row.groups.count)
                    .filter(|g| self.group.is_none_or(|own| own == *g))
                    .flat_map(|g| buzzes(calls, &row, g));
                let each = all.map(|(a, b)| (a, b, "feeding buzz".to_string()));
                times(each.collect())
            }
        }
    }
}

/// For when the rows of a call go away: the one under the pointer gets no
/// `pointerleave`. A row of the medians stays shown.
fn forget_call(state: AppState) {
    let pointed = state.call_figures.pointed();
    let is_call = |p: &Option<Arc<Pointed>>| {
        p.as_ref()
            .is_some_and(|p| matches!(p.what, PointedAt::Call(..)))
    };
    if pointed.try_with_untracked(is_call) == Some(true) {
        let _ = pointed.try_set(None);
    }
}

/// For an element with a figure: shows the figure on the spectrogram while the
/// pointer is on it or it has the keyboard's focus.
fn shows_on_hover<T: Clone + Send + Sync + 'static>(
    point: Callback<Option<T>>,
    what: Option<T>,
) -> impl leptos::attr::Attribute + Clone {
    use wasm_bindgen::JsCast;
    let (pointed, focused) = (what.clone(), what);
    view! {
        <{..}
            on:pointerenter=move |_| point.run(pointed.clone())
            on:pointerleave=move |_| point.run(None)
            on:focusin=move |ev: web_sys::FocusEvent| {
                // A press gives the focus too, and would leave the figure shown
                // after the pointer has gone.
                let to = ev.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok());
                if to.is_some_and(|t| t.matches(":focus-visible").unwrap_or(false)) {
                    point.run(focused.clone());
                }
            }
            on:focusout=move |_| point.run(None)
        />
    }
}

fn khz_text(khz: f64) -> String {
    text::khz(khz * 1000.0)
}

fn whole(v: f64) -> String {
    format!("{v:.0}")
}

/// The first [`IN_LIST`] are columns of the list too.
static ROWS: [Row; 8] = [
    Row {
        name: "Length, ms",
        about: "From where the call rises to 25 dB below its loudest moment, or out of the noise, \
                to where it falls there again.",
        on: Measured::Length,
        figure: Some(Figure::Length),
        value: |c| Figure::Length.of(c),
        write: text::ms,
    },
    Row {
        name: "Peak, kHz",
        about: "The strongest frequency.",
        on: Measured::Peak,
        figure: Some(Figure::Peak),
        value: |c| Figure::Peak.of(c),
        write: khz_text,
    },
    Row {
        name: "Start, kHz",
        about: "The frequency at the start of the call.",
        on: Measured::Point(CallPoint::Start),
        figure: Some(Figure::Start),
        value: |c| Figure::Start.of(c),
        write: khz_text,
    },
    Row {
        name: "Knee, kHz",
        about: "Where a steep sweep turns into a flatter one. Not every call has a knee.",
        on: Measured::Point(CallPoint::Knee),
        figure: None,
        value: |c| Some(f64::from(c.sweep.as_ref()?.knee?.hz) / 1000.0),
        write: khz_text,
    },
    Row {
        name: "Characteristic, kHz",
        about: "The characteristic frequency (Fc): the frequency of the flattest part of the \
                call's second half.",
        on: Measured::Point(CallPoint::Characteristic),
        figure: Some(Figure::Characteristic),
        value: |c| Figure::Characteristic.of(c),
        write: khz_text,
    },
    Row {
        name: "End, kHz",
        about: "The frequency at the end of the call.",
        on: Measured::Point(CallPoint::End),
        figure: Some(Figure::End),
        value: |c| Figure::End.of(c),
        write: khz_text,
    },
    Row {
        name: "Sweep, kHz/ms",
        about: "The mean change in frequency from start to end. It is negative when the \
                frequency falls.",
        on: Measured::Sweep,
        figure: None,
        value: |c| Some(f64::from(c.sweep.as_ref().filter(|_| !c.quiet)?.rate)),
        write: text::rate,
    },
    Row {
        name: "Above noise, dB",
        about: "How much louder the call's loudest moment is than the noise beside the call. \
                In a quiet call, noise hides the start and the end, and the length is too short.",
        on: Measured::AboveNoise,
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
/// that the book has. With `form`, the figures from one source only say so.
pub(crate) fn comparison(
    state: AppState,
    point: Point,
    number: usize,
    call: &Arc<CallFigures>,
    f: &Fit,
    form: Option<Form<'static>>,
) -> impl IntoView {
    // The row under the pointer can go away with the table.
    on_cleanup(move || forget_call(state));
    let rows = ROWS.iter().filter_map(|r| {
        let figure = r.figure?;
        let range = figure.range(f.call)?;
        let typical = typical_text(range)?;
        let own = figure.of(call)?;
        let place = f.of(figure, call)?;
        let is_constant = figure == Figure::Peak && f.is_constant();
        let (name, title) = match is_constant {
            true => ("CF, kHz", Some("Constant frequency")),
            false => (r.name, None),
        };
        let own = match place {
            Against::NotFound => "not found".to_string(),
            Against::Higher => format!("over {}", (r.write)(own)),
            _ => (r.write)(own),
        };
        let note = match place {
            Against::Outside => Some("outside"),
            Against::Higher => Some("in noise"),
            Against::In | Against::NotFound => None,
        };
        let is_outside = place == Against::Outside;
        let why = (place == Against::Higher)
            .then_some("Noise hides the start or end of the call, so this figure is not counted.");
        let is_one_source = form.is_some_and(|form| form.is_one_source(figure.field()));
        Some(view! {
            <tr class="cf-hover" {..shows_on_hover(point, Some((call.clone(), r.on)))}>
                <th scope="row" class:cf-long=figure == Figure::Characteristic title=title>
                    {name}
                </th>
                <td class="voice-num cf-book">
                    {typical}
                    {is_one_source.then(|| view! { <span class="cf-range">"1 source"</span> })}
                </td>
                <td class="voice-num" class:cf-outside=is_outside title=why>
                    {own}
                    {note.map(|note| view! { <span class="cf-range">{note}</span> })}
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
                    <th scope="col" class="voice-num">{format!("Call {number}")}</th>
                </tr>
            </thead>
            <tbody>
                {rows.collect_view()}
            </tbody>
            {together(state, f, form)}
        </table>
    }
}

/// "43.6–54.7", or "about 42.6" where the book has one value and no range.
fn typical_text(range: &Range) -> Option<String> {
    let text = range.label()?;
    Some(match (range.min, range.max) {
        // As in the medians. The word joiners keep it on one line.
        (Some(_), Some(_)) => text.replace(" to ", "\u{2060}–\u{2060}"),
        _ => format!("about {text}"),
    })
}

/// What needs more than one call to compare: the medians of the calls that are like
/// the open one, against the species' typical figures. Nothing is called
/// outside here: an interval is twice as long when a call between is missed.
fn together(state: AppState, f: &Fit, form: Option<Form<'static>>) -> Option<impl IntoView> {
    let search = f.species.search();
    let interval = search.even_interval();
    let is_one_source = form.is_some_and(|form| form.is_one_source("interval_ms"));
    // The sweep of a bat that holds one frequency is only at the ends.
    let rate = f.call.sweep_rate().filter(|_| !f.is_constant());
    let typical = [
        interval.and_then(typical_text),
        rate.map(|rate| format!("about {}", text::rate(rate))),
        search.duty_cycle().map(text::about_share),
    ];
    if typical.iter().all(Option::is_none) {
        return None;
    }
    let found = Memo::new(move |_| {
        let own = link::open_call(state).map_or(Medians::default(), |open| open.medians);
        [
            own.interval_ms.map(text::ms),
            own.sweep_rate.map(text::rate),
            own.duty_cycle.map(text::share),
        ]
    });
    let names = [
        ("Interval, ms", INTERVAL_ABOUT),
        (ROWS[SWEEP_ROW].name, ROWS[SWEEP_ROW].about),
        ("Duty cycle", DUTY_ABOUT),
    ];
    let rows = typical.into_iter().zip(names).enumerate();
    let rows = rows.filter_map(|(i, (typical, (name, about)))| {
        let typical = typical?;
        Some(view! {
            <tr title=about>
                <th scope="row" class:cf-long=i == SWEEP_BELOW>{name}</th>
                <td class="voice-num cf-book">
                    {typical}
                    {(i == 0 && is_one_source).then(|| view! {
                        <span class="cf-range">"1 source"</span>
                    })}
                </td>
                <td class="voice-num">
                    {move || found.with(|f| f[i].clone()).unwrap_or_else(|| "–".to_string())}
                </td>
            </tr>
        })
    });
    Some(view! {
        <tbody class="cf-together">
            <tr class="voice-subhead">
                <td></td>
                <th scope="col" class="voice-num">"Typical"</th>
                <th scope="col" class="voice-num">"Median"</th>
            </tr>
            {rows.collect_view()}
        </tbody>
    })
}

/// Place of the sweep in these rows. With "about" beside it, its name needs two lines
/// in the narrowest sidebar.
const SWEEP_BELOW: usize = 1;

const INTERVAL_ABOUT: &str = "The time from the start of a call to the start of the next one. \
    Longer gaps than 0.6 s are left out.";
const DUTY_ABOUT: &str = "The share of the time that the calls take up.";

/// The calls whose figures are compared with each other, with their places in
/// `calls`: without echoes and other sounds beside bat calls, and without
/// clicks unless there is nothing else.
fn alike(calls: &[CallFigures]) -> Vec<(usize, &CallFigures)> {
    let own = calls.iter().enumerate().zip(counted(calls));
    let own: Vec<(usize, &CallFigures)> =
        own.filter_map(|(c, counts)| counts.then_some(c)).collect();
    let sweeps: Vec<(usize, &CallFigures)> = own
        .iter()
        .copied()
        .filter(|(_, c)| c.sweep.is_some())
        .collect();
    if sweeps.is_empty() {
        own
    } else {
        sweeps
    }
}

/// "44.1–49.0", for the middle half of the calls. With a minus sign, "−0.8 to
/// −0.5".
fn range_text(s: &Spread, write: fn(f64) -> String) -> String {
    let (from, to) = (write(s.from), write(s.to));
    if from == to {
        from
    } else if s.from >= 0.0 {
        // The word joiners keep it on one line.
        format!("{from}\u{2060}–\u{2060}{to}")
    } else {
        format!("{from} to {to}")
    }
}

/// The calls of one group, for its column of the medians.
struct Column<'a> {
    calls: Vec<&'a CallFigures>,
    counted: usize,
    /// Milliseconds.
    intervals: Option<Spread>,
    duty_cycle: Option<f64>,
    buzzes: Vec<(f64, f64)>,
}

impl<'a> Column<'a> {
    /// One for each group, from the lowest. None when there are no two calls to
    /// compare.
    fn all(calls: &'a [CallFigures]) -> Vec<Self> {
        let (row, alike) = (Sequence::of(calls), alike(calls));
        if alike.len() < 2 {
            return Vec::new();
        }
        let is_in = |i: usize, g: usize| row.groups.of[i] == Some(g);
        let column = |g: usize| {
            let gaps = row.intervals.iter().enumerate();
            let gaps = gaps.filter(|(i, _)| is_in(*i, g));
            Self {
                calls: alike
                    .iter()
                    .filter(|(i, _)| is_in(*i, g))
                    .map(|(_, c)| *c)
                    .collect(),
                counted: (0..calls.len()).filter(|i| is_in(*i, g)).count(),
                intervals: Spread::of(gaps.filter_map(|(_, s)| s.map(|s| s * 1000.0))),
                duty_cycle: row.duty_cycles[g],
                buzzes: buzzes(calls, &row, g),
            }
        };
        (0..row.groups.count).map(column).collect()
    }

    fn peak_khz(&self) -> f64 {
        Spread::of(self.calls.iter().filter_map(|c| (ROWS[PEAK_ROW].value)(c)))
            .map_or(0.0, |s| s.median)
    }
}

/// The medians of the group of calls that the one at `open` is in.
fn medians_of(calls: &[CallFigures], open: usize) -> Medians {
    let group = Sequence::of(calls).groups.of.get(open).copied().flatten();
    let own = group.and_then(|g| Column::all(calls).into_iter().nth(g));
    own.map_or(Medians::default(), |own| {
        let rates = own.calls.iter().filter_map(|c| (ROWS[SWEEP_ROW].value)(c));
        Medians {
            interval_ms: own.intervals.as_ref().map(|s| s.median),
            sweep_rate: Spread::of(rates).map(|s| s.median),
            duty_cycle: own.duty_cycle,
        }
    })
}

/// A median with its usual range.
struct Cell {
    value: String,
    range: Option<String>,
}

/// A row of the medians, with a cell for each group of calls.
struct MedianRow {
    name: &'static str,
    about: &'static str,
    cells: Vec<Option<Cell>>,
    /// What to show on the spectrogram.
    shows: Option<MedianOf>,
}

impl MedianRow {
    fn view(self, state: AppState, point: Callback<Option<MedianAt>>) -> AnyView {
        let Self {
            name, about, shows, ..
        } = self;
        let explained = format!("{name}: {about}");
        let explain = move |ev: web_sys::MouseEvent| off::explain(state, &ev, explained.clone());
        let at = move |group| shows.map(|of| MedianAt { of, group });
        let header = view! { <button class="voice-name">{name}</button> };
        let mut cells = self.cells;
        if cells.len() == 1 {
            let values = match cells.remove(0) {
                // A range has a column of its own.
                Some(Cell { value, range })
                    if matches!(shows, Some(MedianOf::Figure(_) | MedianOf::Intervals)) =>
                {
                    view! {
                        <td class="voice-num cf-median">{value}</td>
                        <td class="voice-num cf-all">{range}</td>
                    }
                    .into_any()
                }
                Some(Cell { value, .. }) => {
                    view! { <td class="voice-num" colspan="2">{value}</td> }.into_any()
                }
                None => view! {
                    <td class="voice-num voice-missing" colspan="2">"not found"</td>
                }
                .into_any(),
            };
            return view! {
                <tr
                    class:cf-hover=shows.is_some()
                    {..shows_on_hover(point, at(None))}
                    title=about
                    on:click=explain
                >
                    <th scope="row">{header}</th>
                    {values}
                </tr>
            }
            .into_any();
        }
        let cells = cells.into_iter().enumerate().map(|(g, cell)| {
            let is_missing = cell.is_none();
            let (value, range) = match cell {
                Some(c) => (c.value, c.range),
                None => ("not found".to_string(), None),
            };
            view! {
                <td
                    class="voice-num"
                    class:voice-missing=is_missing
                    class:cf-hover-cell=shows.is_some()
                    {..shows_on_hover(point, at(Some(g)))}
                >
                    {value}
                    {range.map(|r| view! { <span class="cf-range">{r}</span> })}
                </td>
            }
        });
        view! {
            <tr title=about on:click=explain>
                <th scope="row" class:cf-hover-cell=shows.is_some() {..shows_on_hover(point, at(None))}>
                    {header}
                </th>
                {cells.collect_view()}
            </tr>
        }
        .into_any()
    }
}

/// The heading of the medians with a column for each group of calls.
fn group_headings(columns: &[Column], point: Callback<Option<MedianAt>>) -> impl IntoView {
    let each = columns.iter().enumerate().map(|(g, c)| {
        let khz = format!("{:.0}\u{a0}kHz", c.peak_khz());
        let of = MedianOf::Figure(PEAK_ROW);
        let at = MedianAt { of, group: Some(g) };
        view! {
            <th
                scope="col"
                class="voice-num cf-hover-cell"
                title="Calls near this frequency. Groups can be different bats, or one bat that calls at two frequencies."
                {..shows_on_hover(point, Some(at))}
            >
                <span class="cf-group">{khz}</span>
                <span class="cf-group-count">{count(c.counted, "call", "calls")}</span>
            </th>
        }
    });
    view! {
        <tr class="voice-subhead cf-groups">
            <td>"Median and usual range"</td>
            {each.collect_view()}
        </tr>
    }
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The harmonics, such as "1st measured" and "3rd −18 dB".
fn harmonics_text(c: &CallFigures) -> Option<Vec<String>> {
    let s = c.sweep.as_ref()?;
    let measured = s.harmonic?;
    let each = s.harmonics.iter().map(|h| {
        let db = format!("{:+.0}", h.db).replace('-', "\u{2212}");
        format!("{} {db}\u{a0}dB", text::ordinal(h.number))
    });
    let measured = format!("{} measured", text::ordinal(measured));
    Some(std::iter::once(measured).chain(each).collect())
}

/// From the first to the last call of each feeding buzz of group `group`,
/// seconds.
fn buzzes(calls: &[CallFigures], row: &Sequence, group: usize) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::new();
    let mut before = false;
    let each = calls.iter().zip(&row.phases).zip(&row.groups.of);
    for ((c, p), _) in each.filter(|(_, of)| **of == Some(group)) {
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

/// The place of `call` among the detector's results, whose boxes are on the
/// spectrogram. Both lists have the same calls, but the measured start and end
/// are more exact.
fn detection_of(state: AppState, call: &CallFigures) -> Option<usize> {
    if !region::step::searched(state) {
        return None;
    }
    let shared = |from: f64, to: f64| to.min(call.end_s) - from.max(call.start_s);
    state.call_detection.detected().with(|all| {
        let each = all.iter().enumerate();
        each.map(|(i, d)| (i, shared(d.start_s, d.end_s)))
            .filter(|(_, s)| *s > 0.0)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    })
}

/// The list's row that is open, and the figures under it.
fn open_row(list: NodeRef<leptos::html::Table>) -> Option<(web_sys::Element, web_sys::Element)> {
    let row = list.get_untracked()?.query_selector("tr.selected").ok()??;
    let figures = row.next_element_sibling()?;
    Some((row, figures))
}

/// Scrolls the open row and its figures into view, after they are drawn. A row
/// that was pressed at `pressed_y` first goes back to that place: the figures
/// of another row above it are closed now.
fn show_open_row(list: NodeRef<leptos::html::Table>, pressed_y: Option<f64>) {
    spawn_local(async move {
        next_frame().await;
        let Some((row, figures)) = open_row(list) else {
            return;
        };
        if let Some(y) = pressed_y {
            if let Ok(Some(panel)) = row.closest(".sidebar-panel") {
                let moved = row.get_bounding_client_rect().top() - y;
                panel.set_scroll_top(panel.scroll_top() + moved.round() as i32);
            }
        }
        let options = web_sys::ScrollIntoViewOptions::new();
        options.set_block(web_sys::ScrollLogicalPosition::Nearest);
        figures.scroll_into_view_with_scroll_into_view_options(&options);
        row.scroll_into_view_with_scroll_into_view_options(&options);
    });
}

#[component]
pub(super) fn CallFiguresPanel() -> impl IntoView {
    let state = expect_context::<AppState>();
    call_figures::tab_opened(state);
    let is_open = Memo::new(move |_| call_figures::open_sound(state).is_some());

    let part = Memo::new(move |_| region::shown_part(state, tabs::bat_calls()));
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

    // The species chosen for the calls of the recording that the list is of. Not
    // of the part: there is none while the sidebar is closed, and the marks stay.
    let recording = Memo::new(move |_| {
        list.with(|l| {
            l.as_ref()
                .map(|l| (l.part.sound.key.file, l.part.sound.key.rate))
        })
    });
    // Not a memo: an effect that reads a memo and another memo that depends on it
    // can miss a change of the first (`update_if_necessary` in `reactive_graph`
    // 0.2.16, when the second is asked first and has not changed).
    let chosen_species = move || {
        let (file, rate) = recording.get()?;
        link::chosen(state, file, rate)
    };
    let index = Memo::new(move |_| {
        list.with(|l| {
            let l = l.as_ref()?;
            let chosen = state.call_figures.chosen().get();
            let chosen = chosen.filter(|c| c.sound == l.part.sound.id());
            // The bat that the user chose a call of, after that call is out of view.
            let is_same_bat = |c: &CallFigures| {
                let last = chosen.as_ref().zip(chosen_species());
                last.is_none_or(|(last, s)| s.is_same_kind(last.hz, c))
            };
            index_shown(&l.calls, chosen.as_ref().map(|c| c.start_s), is_same_bat)
        })
    });
    let call = move || -> Option<CallFigures> {
        let i = index.get()?;
        list.with(|l| l.as_ref()?.calls.get(i).cloned())
    };

    // The bat book.
    let named = Memo::new(move |_| link::in_metadata(state).map(|s| s.id.as_str()));
    // What the user chose, here or in the Bat book. The outer `None`: nothing.
    let choice = Memo::new(move |_| {
        let chosen = chosen_species().and_then(|c| c.species_of(&call()?));
        chosen.or_else(|| link::picked_in_book(state).map(Some))
    });
    let compared = Memo::new(move |_| choice.get().unwrap_or_else(|| named.get()));
    let region_species = Memo::new_with_compare(
        move |_| book::species_of(state.bat_book.region().get()),
        |a, b| match (a, b) {
            (Some(a), Some(b)) => {
                let same = |(a, b): (&Candidate, &Candidate)| {
                    a.species.id == b.species.id && a.commonness == b.commonness
                };
                a.len() != b.len() || !a.iter().zip(b).all(same)
            }
            _ => true,
        },
    );
    let typical = move |call: &CallFigures, species: &str| {
        let call = Some(call).filter(|c| book::has_typical(c))?;
        let fit = book::fit(call, call_sketch::for_species(species)?)?;
        fit.place(call, named.get() == Some(species))
    };
    // The calls of the other bats in the list, with their own species.
    let beside = move |open: &CallFigures| -> Vec<ComparedCall> {
        let Some((chosen, l)) = chosen_species().zip(list.get()) else {
            return Vec::new();
        };
        let was_open = state.call_figures.chosen().get();
        let was_open = was_open.filter(|c| c.sound == l.part.sound.id());
        let before = was_open.map_or_else(Vec::new, |c| c.before);
        let each = chosen.beside(open, &l.calls, &before).into_iter();
        each.filter_map(|(i, species)| {
            let call = &l.calls[i];
            Some(ComparedCall {
                typical: typical(call, species)?,
                call: call.clone(),
            })
        })
        .collect()
    };

    Effect::new(move |_| {
        let sound = list.with(|l| l.as_ref().map(|l| l.part.sound.id()));
        let shown = sound.zip(call()).map(|(sound, call)| {
            Arc::new(ShownCall {
                sound,
                typical: compared.get().and_then(|s| typical(&call, s)),
                beside: beside(&call),
                call,
            })
        });
        state.call_figures.shown().set(shown);
    });
    // For the Bat book tab. Not cleared with this tab.
    Effect::new(move |_| {
        let Some((sound, (file, rate))) = list
            .with(|l| l.as_ref().map(|l| l.part.sound.id()))
            .zip(recording.get())
        else {
            return;
        };
        let open = call().zip(index.get()).map(|(call, i)| {
            Arc::new(OpenCall {
                sound,
                file,
                rate,
                number: i + 1,
                call,
                medians: list.with(|l| {
                    l.as_ref()
                        .map(|l| medians_of(&l.calls, i))
                        .unwrap_or_default()
                }),
            })
        });
        state.call_figures.open_call().set(open);
    });
    // The figure under the pointer.
    let show_pointed = move |what: Option<PointedAt>| {
        let sound = list.try_with_untracked(|l| l.as_ref().map(|l| l.part.sound.id()));
        let pointed = what.zip(sound.flatten());
        let pointed = pointed.map(|(what, sound)| Arc::new(Pointed { sound, what }));
        let was = state.call_figures.pointed();
        if pointed.is_some() || was.try_with_untracked(Option::is_some) == Some(true) {
            let _ = was.try_set(pointed);
        }
    };
    let point: Point = Callback::new(move |figure: Option<(Arc<CallFigures>, Measured)>| {
        show_pointed(figure.map(|(call, figure)| PointedAt::Call(call, figure)));
    });
    on_cleanup(move || {
        let _ = state.call_figures.pointed().try_set(None);
        let _ = state.call_figures.shown().try_set(None);
        let _ = state.call_figures.listed().try_set(None);
    });

    let table = NodeRef::<leptos::html::Table>::new();
    let show_call = move |i: usize| {
        let Some((sound, call)) = list.with_untracked(|l| {
            let l = l.as_ref()?;
            Some((l.part.sound.id(), l.calls.get(i)?.clone()))
        }) else {
            return;
        };
        call_figures::choose(state, &sound, &call);
        // The other bat's species, when the Bat book shows one.
        let own = untrack(chosen_species).and_then(|c| c.species_of(&call));
        if let Some(species) = own.flatten() {
            if state.bat_book.ref_open().get_untracked() {
                follow_calls(state, species, false);
            }
        }
        region::step::show(
            state,
            &region::Item {
                start_s: call.start_s,
                end_s: call.end_s,
                band: None,
            },
        );
    };

    // A call chosen in the picture or with the arrows: show its row.
    let pressed_y = StoredValue::new(None::<f64>);
    Effect::new(move |before: Option<()>| {
        state.call_figures.chosen().track();
        let y = pressed_y.try_update_value(Option::take).flatten();
        if before.is_some() {
            show_open_row(table, y);
        }
    });
    // Its box, for the "Call detection results" overlay and the bar's
    // "Detected call".
    Effect::new(move |_| {
        let Some(chosen) = state.call_figures.chosen().get() else {
            return;
        };
        let call = call().filter(|c| (c.start_s - chosen.start_s).abs() < 0.002);
        let detection = call.and_then(|c| detection_of(state, &c));
        if detection.is_some() && state.call_detection.selected_index().get_untracked() != detection
        {
            state.call_detection.selected_index().set(detection);
        }
    });
    let hover = move |i: Option<usize>| {
        let call = i.and_then(|i| list.with_untracked(|l| l.as_ref()?.calls.get(i).cloned()));
        let detection = untrack(|| call.and_then(|c| detection_of(state, &c)));
        if state.call_detection.hovered_index().get_untracked() != detection {
            state.call_detection.hovered_index().set(detection);
        }
    };
    on_cleanup(move || {
        let _ = state.call_detection.hovered_index().try_set(None);
    });

    let no_bats = move || {
        let has_others_only = list.with(|l| {
            l.as_ref()
                .is_some_and(|l| l.others > 0 && !l.calls.iter().any(CallFigures::is_bat_call))
        });
        has_others_only.then(|| {
            view! { <div class="voice-hint cf-note">"No bat calls found. Other sounds are listed."</div> }
        })
    };

    // How many calls there are.
    let heading = move || {
        let (bats, echoes) = list.with(|l| {
            let calls = l.as_ref().map(|l| l.calls.clone()).unwrap_or_default();
            let bats = calls.iter().filter(|c| c.is_bat_call()).count();
            (bats, calls.iter().filter(|c| c.is_echo()).count())
        });
        (bats > 0).then(|| {
            view! {
                <div class="cf-heading">
                    <div class="cf-count">{count(bats, "bat call", "bat calls")}</div>
                    {(echoes > 0).then(|| view! {
                        <div class="cf-echoes" title="Echoes are left out of the medians">
                            {count(echoes, "echo", "echoes")}
                        </div>
                    })}
                </div>
            }
        })
    };

    // What the calls have in common, one by one and as a row of calls.
    let all_medians = RwSignal::new(false);
    let median_at = RwSignal::new(None::<MedianAt>);
    let point_median = Callback::new(move |at| {
        let _ = median_at.try_set(at);
    });
    // Also when more calls are found while the pointer stays on the row.
    Effect::new(move |was: Option<bool>| {
        let at = median_at.get();
        let marks = at.and_then(|at| {
            let calls = list.with(|l| l.as_ref().map(|l| l.calls.clone()))?;
            at.marks(&calls)
        });
        if at.is_some() || was == Some(true) {
            show_pointed(marks);
        }
        at.is_some()
    });
    let medians = move || {
        let calls = list
            .with(|l| l.as_ref().map(|l| l.calls.clone()))
            .unwrap_or_default();
        let columns = Column::all(&calls);
        if columns.is_empty() {
            // The row under the pointer goes away with the table.
            point_median.run(None);
            return None;
        }
        let all = all_medians.get();
        let median = |i: usize| {
            let r = &ROWS[i];
            let cell = |c: &Column| {
                let s = Spread::of(c.calls.iter().filter_map(|c| (r.value)(c)))?;
                let has_range = c.calls.len() >= LEAST_FOR_RANGE;
                Some(Cell {
                    value: (r.write)(s.median),
                    range: has_range.then(|| range_text(&s, r.write)),
                })
            };
            MedianRow {
                name: r.name,
                about: r.about,
                cells: columns.iter().map(cell).collect(),
                shows: Some(MedianOf::Figure(i)),
            }
        };
        let mut rows: Vec<MedianRow> = (0..IN_LIST).map(median).collect();
        let interval = |c: &Column| {
            let gaps = c.intervals.as_ref()?;
            Some(Cell {
                value: text::ms(gaps.median),
                range: (c.counted > LEAST_FOR_RANGE).then(|| range_text(gaps, text::ms)),
            })
        };
        rows.push(MedianRow {
            name: "Interval, ms",
            about: INTERVAL_ABOUT,
            cells: columns.iter().map(interval).collect(),
            shows: Some(MedianOf::Intervals),
        });
        if all {
            rows.extend((IN_LIST..ROWS.len()).map(median));
        }
        // A row that no call has a value for is left out.
        rows.retain(|r| r.cells.iter().any(Option::is_some));
        if columns.iter().any(|c| c.intervals.is_some()) {
            let single = |value: String| Cell { value, range: None };
            if all {
                let each = |c: &Column| {
                    let gaps = c.intervals.as_ref()?;
                    Some(single(format!("{:.1}", 1000.0 / gaps.median)))
                };
                rows.push(MedianRow {
                    name: "Calls per second",
                    about: "1 second divided by the median interval.",
                    cells: columns.iter().map(each).collect(),
                    shows: None,
                });
                let each = |c: &Column| Some(single(text::share(c.duty_cycle?)));
                rows.push(MedianRow {
                    name: "Duty cycle",
                    about: DUTY_ABOUT,
                    cells: columns.iter().map(each).collect(),
                    shows: None,
                });
            }
            // One that was found is worth a row at any time.
            let has_buzz = columns.iter().any(|c| !c.buzzes.is_empty());
            if all || has_buzz {
                let each = |c: &Column| match c.buzzes.as_slice() {
                    [] => None,
                    [(from, to)] => Some(single(format_time_range_short(*from, *to))),
                    more => Some(single(format!("{} found", more.len()))),
                };
                rows.push(MedianRow {
                    name: "Feeding buzz",
                    about: "Very quick, short calls after calls that come closer and closer together: the bat is catching an insect.",
                    cells: columns.iter().map(each).collect(),
                    shows: has_buzz.then_some(MedianOf::Buzzes),
                });
            }
        }
        let heading = match columns.as_slice() {
            [one] => {
                let n = one.calls.len();
                view! {
                    <tr class="voice-subhead">
                        <td></td>
                        <th scope="col" class="voice-num" title=format!("The median of {n} calls")>"Median"</th>
                        <th scope="col" class="voice-num" title="The middle half of the calls">
                            {(n >= LEAST_FOR_RANGE).then_some("Usual range")}
                        </th>
                    </tr>
                }
                .into_any()
            }
            several => group_headings(several, point_median).into_any(),
        };
        let rows: Vec<AnyView> = rows
            .into_iter()
            .map(|r| r.view(state, point_median))
            .collect();
        Some(view! {
            <table class="voice-table cf-medians">
                <thead>{heading}</thead>
                <tbody>{rows}</tbody>
            </table>
            <button class="cf-link cf-more" on:click=move |_| all_medians.update(|a| *a = !*a)>
                {if all { "Less medians" } else { "More medians" }}
            </button>
        })
    };

    let all_species = RwSignal::new(false);
    let species = move || {
        let call = call().filter(book::has_typical)?;
        let number = index.get()? + 1;
        let (file, rate) = recording.get()?;
        let open = Arc::new(OpenCall {
            sound: list.with(|l| l.as_ref().map(|l| l.part.sound.id()))?,
            file,
            rate,
            number,
            call: call.clone(),
            medians: Medians::default(),
        });
        // `None`: closes the comparison.
        let compare = Callback::new(move |species: Option<&'static str>| {
            link::compare(state, &open, species);
        });
        let region = state.bat_book.region().get();
        let fits = region_species.with(|s| book::ranked(&call, s));
        let total = fits.len();
        let has_commonness = fits.iter().any(|f| f.commonness.is_some());
        let names = Names::of(state);
        let all = all_species.get();

        // The species of the other bats, whose calls have lists of their own.
        let against = call.clone();
        let others = move || {
            let calls = list.with(|l| l.as_ref().map(|l| l.calls.clone()))?;
            let all = chosen_species()?.others(&against, &calls);
            let each = all.into_iter().filter_map(|(hz, id)| {
                let name = book::species_name(call_sketch::for_species(id)?);
                let remove = move |_| {
                    if let Some(mut all) = untrack(chosen_species) {
                        all.remove(id);
                        state.call_figures.species().set(Some(all));
                    }
                };
                Some(view! {
                    <div class="cf-other-bat">
                        <span>
                            {format!("Calls near {:.0}\u{a0}kHz: ", hz / 1000.0)}
                            <span class="cf-other-name">{name}</span>
                        </span>
                        <button
                            class="cf-step"
                            title=format!("Remove {name}")
                            aria-label=format!("Remove {name}")
                            on:click=remove
                        >"\u{00d7}"</button>
                    </div>
                })
            });
            Some(each.collect_view())
        };
        // `place`: its place in the order. `None`: it is in no list of the region.
        let against = Arc::new(call.clone());
        let row = |place: Option<usize>, f: Fit| {
            let id = f.species.id.as_str();
            let against = against.clone();
            let mut about = names.known(id, f.commonness).text();
            if place.is_none() {
                let in_region = region_name(region);
                about.push_str(&format!(", not in the {in_region} book"));
            }
            let (fitting, of) = f.in_range;
            let is_open = move || choice.get().flatten() == Some(id);
            let is_weak = !f.is_close();
            let scientific = &f.species.scientific_name;
            let title = format!("{scientific}: compare with this species");
            let name = f.name();
            view! {
                <button
                    class="cf-species"
                    class:selected=is_open
                    class:cf-in-picture=move || compared.get() == Some(id)
                    class:cf-weak=is_weak
                    aria-expanded=move || is_open().to_string()
                    title=title
                    on:click=move |_| compare.run((!untrack(is_open)).then_some(id))
                >
                    <span class="cf-place">{place.map(|i| i + 1)}</span>
                    <span class="cf-species-name">
                        {name}
                        {(!about.is_empty()).then(|| view! { <span class="cf-known">{about}</span> })}
                    </span>
                    <span class="cf-fitting">{(of > 0).then(|| format!("{fitting} of {of}"))}</span>
                </button>
                {move || is_open().then(|| view! {
                    {comparison(state, point, number, &against, &f, None)}
                    <button
                        class="cf-link cf-more"
                        on:click=move |_| {
                            follow_calls(state, id, false);
                            open_species_text(state);
                        }
                    >
                        "Open in Bat book"
                    </button>
                })}
            }
        };

        // The species that the metadata names, when it has no place in the list.
        let unlisted = named
            .get()
            .filter(|id| fits.iter().all(|f| f.species.id != *id));
        let unlisted = unlisted.map(|id| {
            let sketch = call_sketch::for_species(id);
            match sketch.and_then(|s| book::fit(&call, s)) {
                Some(f) => row(None, f).into_any(),
                None => {
                    let name = crate::bat_book::data::species(id).map(|s| s.name.as_str());
                    view! {
                        <button
                            class="cf-species cf-weak"
                            title="Open in Bat book"
                            on:click=move |_| {
                                follow_calls(state, id, false);
                                open_species_text(state);
                            }
                        >
                            <span class="cf-place"></span>
                            <span class="cf-species-name">
                                {name}
                                <span class="cf-known">"metadata, no call figures in the Bat book"</span>
                            </span>
                        </button>
                    }
                    .into_any()
                }
            }
        });
        // Folded: the closest few, the one that the metadata names and the one
        // that is compared, each with its place in the whole list.
        let chosen = compared.get_untracked();
        let nearest = fits.iter().take_while(|f| f.is_close()).count();
        let is_shown = |i: usize, f: &Fit| {
            let id = Some(f.species.id.as_str());
            all || i < nearest.min(FIRST_SPECIES) || id == named.get() || id == chosen
        };
        let rows: Vec<_> = fits
            .into_iter()
            .enumerate()
            .filter(|(i, f)| is_shown(*i, f))
            .map(|(i, f)| row(Some(i), f))
            .collect();

        let place = SettingsPlace::Menu(LayerPanel::BatBook);
        let choose_region = move |ev: web_sys::MouseEvent| {
            ev.stop_propagation();
            place.open(state);
        };
        let is_worldwide = region == BatBookRegion::Global;
        // With the region of the recording, the right species is among the
        // first 5 about twice as often (`research/call-figures/rank.py`).
        let (_, region_from) = region_text(state);
        let from = region_from.clone();
        let heading = if is_worldwide {
            view! {
                {format!("Closest of {total} bats worldwide. ")}
                <button class="cf-link cf-region" on:click=choose_region>"Choose a region"</button>
            }
            .into_any()
        } else {
            view! {
                {format!("Closest of {total} bats in ")}
                <button class="cf-link cf-region" title=region_from on:click=choose_region>
                    {region_name(region)}
                </button>
                {has_commonness.then(|| view! { <div>"Common bats rank higher"</div> })}
            }
            .into_any()
        };
        let order = if is_worldwide {
            "Compared by length, peak, start, characteristic and end frequency."
        } else {
            "Compared by length, peak, start, characteristic and end frequency. When two species are about equally close, the one that is more common in the region is first."
        };
        let without = match is_worldwide {
            true => 0,
            false => get_manifest(region).entries.len().saturating_sub(total),
        };
        Some(view! {
            <div class="cf-section">
                <div class="cf-section-head">
                    <span class="cf-section-name">
                        {format!("Species with calls like call {number}")}
                    </span>
                    <button class="cf-link" on:click=move |_| all_species.update(|a| *a = !*a)>
                        {if all { "Show less" } else { "Show all" }}
                    </button>
                </div>
                <div class="cf-section-head cf-order">
                    <div title=order>{heading}</div>
                    <span
                        class="cf-fitting"
                        title="How many of the call's figures are in the species' usual range"
                    >"Figures in range"</span>
                </div>
                {from.filter(|_| all).map(|from| view! {
                    <div class="voice-hint cf-note">{from}</div>
                })}
                {(nearest == 0).then(|| view! {
                    <div class="voice-hint cf-note">"No species has a similar call."</div>
                })}
                {rows}
                {unlisted}
                {(all && without > 0).then(|| view! {
                    <div class="voice-hint cf-note">
                        {format!("{without} more species without call figures")}
                    </div>
                })}
                // Under the list: it comes and goes when a species is pressed,
                // and the pressed row has to stay where it is.
                {others}
                {accuracy_note()}
            </div>
        })
    };

    // Which call is open, with the calls beside it.
    let steps = move || {
        let n = list.with(|l| l.as_ref().map_or(0, |l| l.calls.len()));
        let i = index.get().filter(|_| n > 1)?;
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
        Some(view! {
            <div class="cf-steps">
                {step(i.checked_sub(1), "Previous call", "\u{2039}")}
                <span>{format!("{} of {n}", i + 1)}</span>
                {step(Some(i + 1), "Next call", "\u{203a}")}
            </div>
        })
    };

    let select = move |c: &CallFigures| {
        state.interaction.selection().set(Some(Selection {
            time_start: c.start_s,
            time_end: c.end_s,
            freq_low: Some(f64::from(c.lo_hz)),
            freq_high: Some(f64::from(c.hi_hz)),
        }));
        let focus = state.interaction.active_focus();
        focus.set(Some(ActiveFocus::TransientSelection));
    };
    // Under the open row: what its name means, and its other figures.
    let details = move |c: Arc<CallFigures>, counts: bool, is_marked: bool| {
        // The row under the pointer can go away with the table.
        on_cleanup(move || forget_call(state));
        let rows = ROWS[IN_LIST..].iter().filter_map(|r| {
            let own = (r.write)((r.value)(&c)?);
            let about = r.about;
            let explained = format!("{}: {about}", r.name);
            let (first, rest) = r.name.split_at(r.name.find(' ').unwrap_or(r.name.len()));
            Some(view! {
                <tr
                    class="cf-hover"
                    title=about
                    on:click=move |ev: web_sys::MouseEvent| off::explain(state, &ev, explained.clone())
                    {..shows_on_hover(point, Some((c.clone(), r.on)))}
                >
                    <th scope="row">
                        <button class="voice-name">
                            // The mark stays on the first word's line.
                            <span class="cf-first">{r.point().map(point_mark)}{first}</span>
                            {rest}
                        </button>
                    </th>
                    <td class="voice-num">{own}</td>
                </tr>
            })
        });
        let rows = rows.collect_view();
        let harmonics = harmonics_text(&c).map(|h| {
            view! {
                <tr
                    class="cf-hover"
                    title="The figures are of the measured harmonic. The others have their level against it."
                    {..shows_on_hover(point, Some((c.clone(), Measured::Harmonics)))}
                >
                    <th scope="row">"Harmonics"</th>
                    <td class="voice-num">
                        {h.into_iter().map(|h| view! { <div>{h}</div> }).collect_view()}
                    </td>
                </tr>
            }
        });
        let meaning = text::meaning(&c);
        let in_noise = c.ends_in_noise;
        view! {
            <tr class="cf-open">
                <td colspan="5">
                    <div class="cf-meaning">{meaning}</div>
                    {(!counts).then(|| view! {
                        <div class="voice-hint cf-note">"Left out of the medians."</div>
                    })}
                    {is_marked.then(|| view! {
                        <div class="voice-hint cf-note">
                            "No separate call found. The whole selection is measured as one sound."
                        </div>
                    })}
                    {in_noise.then(|| view! {
                        <div class="voice-hint cf-note">
                            "Noise hides the start or end, so the call is longer than shown."
                        </div>
                    })}
                    <table class="voice-table cf-figures">
                        <tbody>{rows}{harmonics}</tbody>
                    </table>
                    {(!is_marked).then(|| view! {
                        <button
                            class="cf-link"
                            title="Select this call on the spectrogram, to play it, zoom to it or annotate it"
                            on:click=move |_| select(&c)
                        >"Select"</button>
                    })}
                </td>
            </tr>
        }
    };

    let all_calls = RwSignal::new(false);
    // A call further down can be chosen in the picture.
    let lists_all = Memo::new(move |_| all_calls.get() || index.get() >= Some(FIRST_CALLS));
    let calls = move || {
        let l = list.get().filter(|l| !l.calls.is_empty())?;
        let n = l.calls.len();
        let Sequence {
            phases, counted, ..
        } = Sequence::of(&l.calls);
        let most = if lists_all.get() { n } else { FIRST_CALLS };
        let precision = if l.part.len_secs() < 10.0 { 3 } else { 2 };
        let params = state.call_detection_params();
        let is_marked = l.is_marked;
        let rows: Vec<_> = (0..n.min(most))
            .map(|i| {
                let c = Arc::new(l.calls[i].clone());
                let counts = counted[i];
                let phase = phases[i].map(|p| match p {
                    Phase::Approach => " approach",
                    Phase::Buzz => " buzz",
                });
                let is_open = Memo::new(move |_| index.get() == Some(i));
                view! {
                    <tr
                        class="detection-row"
                        class:selected=is_open
                        class:cf-quiet=!counts
                        on:click=move |ev: web_sys::MouseEvent| {
                            use wasm_bindgen::JsCast;
                            let row = ev.current_target();
                            let row = row.and_then(|t| t.dyn_into::<web_sys::Element>().ok());
                            pressed_y.set_value(row.map(|r| r.get_bounding_client_rect().top()));
                            show_call(i);
                        }
                        on:pointerenter=move |ev: web_sys::PointerEvent| {
                            if ev.pointer_type() == "mouse" {
                                hover(Some(i));
                            }
                        }
                        on:pointerleave=move |_| hover(None)
                    >
                        <td class="detection-col-num">{i + 1}</td>
                        <td class="detection-col-num">
                            {crate::format_time::format_time_display(c.start_s, precision)}
                        </td>
                        <td class="detection-col-kind" title=c.kind.map(|k| kind_tooltip(k, &params))>
                            <span class="cf-name">{text::name(&c)}</span>
                            {phase.map(|p| view! { <span class="cf-phase">{p}</span> })}
                        </td>
                        <td class="detection-col-num" {..shows_on_hover(point, Some((c.clone(), Measured::Peak)))}>
                            {text::khz(f64::from(c.peak_hz))}
                        </td>
                        <td class="detection-col-num" {..shows_on_hover(point, Some((c.clone(), Measured::Length)))}>
                            {text::ms(c.length_ms())}
                        </td>
                    </tr>
                    {move || is_open.get().then(|| details(c.clone(), counts, is_marked))}
                }
            })
            .collect();
        Some(view! {
            <table class="detection-table cf-list" node_ref=table>
                <thead>
                    <tr>
                        <th scope="col" class="detection-col-num">"#"</th>
                        <th scope="col" class="detection-col-num">"Start"</th>
                        <th scope="col">"Name"</th>
                        <th scope="col" class="detection-col-num" title=ROWS[1].about>"kHz"</th>
                        <th scope="col" class="detection-col-num" title=ROWS[0].about>"ms"</th>
                    </tr>
                </thead>
                <tbody>{rows}</tbody>
            </table>
            {(n > most).then(|| view! {
                <button class="cf-link cf-more" on:click=move |_| all_calls.set(true)>
                    {format!("Show all {n}")}
                </button>
            })}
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
            view! {
                <div class="voice-message">{format!("No calls or clicks found in {range}.")}</div>
                <div class="voice-hint cf-note">"Lower the threshold in the settings to find fainter sounds."</div>
            }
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
            <div class="cf-panel" style=format!("--cf-typical: {TYPICAL_COLOR}")>
                <crate::components::overlay_row::OverlayRow
                    overlay=crate::overlays::Overlay::CallFigures
                    label="On spectrogram"
                    no_settings=true
                />
                <div class="part-result" class:old=move || found.is_old()>
                    {nothing}
                    {no_bats}
                    {heading}
                    {medians}
                    {species}
                </div>
                <div
                    class="voice-actions cf-actions"
                    style:display=move || {
                        if save_off.get() == Some(Off::NoCallFigures) { "none" } else { "" }
                    }
                >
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
                <div class="part-result cf-calls" class:old=move || found.is_old()>
                    {others}
                    {steps}
                    {calls}
                </div>
            </div>
        </Show>
    }
}
