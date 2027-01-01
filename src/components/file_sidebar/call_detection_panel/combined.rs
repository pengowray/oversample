//! The combined scan's panel (`crate::classifier::combined`): one action
//! (Download, Analyse, or progress through its models), the settings in
//! force, one list of what was found grouped as Birds, Bats, Other animals
//! and Noise, and the models' credits.
//!
//! The list reads each model's own results, so picking that model in the
//! method drop-down afterwards shows the same results in full (rows above
//! the spectrogram, every window, annotations). The species below the minimum
//! confidence come last in each group, grey and marked "low".

use super::classifier_section::{
    combined_status, downloading_text, mb, model_files, AUTO_ANALYSE_MAX_SECS,
};
use super::coverage::{self, Coverage};
use super::in_recording::LOW_ROWS;
use super::listed::{listed, Listed};
use super::live_view::LiveView;
use super::model_line::model_line;
use super::parts::{action_block, download_progress, longer, no_recording, section_head, Busy};
use super::rows::{hidden_birds, low_before, low_for, no_swatch, species_swatch, unlikely_flag};
use super::settings::{keep_location_list, place_fact, place_rows};
use super::{count, search_when_open};
use crate::call_annotations::kind_label;
use crate::canvas::box_class::{call_class, BoxClass};
use crate::channel_choice::MeasuredChannels;
use crate::classifier::{
    self, boxes, combined, summary, ClassifierRun, DownloadStatus, Method, MethodFacts, RunStatus,
};
use crate::components::accuracy_note::accuracy_note;
use crate::components::off_button::OffButton;
use crate::live_embedding;
use crate::dsp::call_detect::CallKind;
use crate::off::{self, Off};
use crate::progress_text::percent;
use oversample_core::dsp::digital_signals::DigitalKind;
use oversample_core::dsp::noise_events::NoiseKind;
use crate::state::store_fields::*;
use crate::state::{AppState, ClassifierStateStoreFields};
use leptos::prelude::*;

/// The groups of the list, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Group {
    /// Bird boxes before BirdNET+ V3.0 has scored the file
    /// (`boxes::NOT_NAMED`): Just-Bird also boxes speech, insects and frogs.
    NotNamed,
    Birds,
    Bats,
    OtherAnimals,
    Noise,
}

impl Group {
    fn title(self) -> &'static str {
        match self {
            Group::NotNamed => boxes::NOT_NAMED_GROUP,
            Group::Birds => "Birds",
            Group::Bats => "Bats",
            Group::OtherAnimals => "Other animals",
            Group::Noise => "Noise",
        }
    }

    /// The class of the marker beside its heading: a box as the spectrogram
    /// draws the group's.
    fn box_marker(self) -> &'static str {
        match self {
            Group::Noise => "map-key cd-swatch cd-swatch-noise",
            _ => "map-key cd-swatch cd-swatch-box",
        }
    }
}

/// What a press on a row shows.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Show {
    /// A stretch of time, from start to end in seconds.
    Time(f64, f64),
    /// A bird box: start and end in seconds, and lowest frequency.
    Box(f64, f64, f64),
}

#[derive(Clone, Debug, PartialEq)]
struct Row {
    group: Group,
    name: String,
    /// A named species, counted in the heading.
    species: bool,
    /// "12 boxes", "3 windows".
    found: String,
    /// Windows where the species is the best match but below the minimum, of
    /// a species that is above it in others: "5 low" under `found`.
    low: usize,
    /// For ordering: boxes, windows or detections.
    n: usize,
    best: Option<f32>,
    /// For a species that only has low matches: the confidence they are below.
    /// That is the model's minimum confidence, or for a bird box the one that
    /// names a box ([`boxes::NAME_FROM`]). The row is grey and marked "low",
    /// and not counted in the heading.
    below: Option<f32>,
    /// `below` is the one that names a box.
    below_names_box: bool,
    /// A bird unlikely at the place and month (`classifier::location`).
    unlikely: bool,
    /// Its colour on the spectrogram, for a bat species that has one
    /// (`overlays::SPECIES_COLOURS`).
    colour: Option<usize>,
    show: Option<Show>,
    title: String,
}

/// [`rows`] with the birds marked that are unlikely at the place and month, or
/// without them. The second is how many were left out. Reactive.
fn placed_rows(state: AppState, file: u64, listed: Listed) -> (Vec<Row>, usize) {
    let mut rows = rows(state, file, listed);
    let method = Method::BirdNetV3;
    if !classifier::location::marks(state, file) {
        return (rows, 0);
    }
    state.classifier.results().with(|m| {
        let Some(run) = m.get(&classifier::run_key(state, file, method)) else {
            return;
        };
        for r in rows.iter_mut().filter(|r| r.group == Group::Birds && r.species) {
            let label = (run.labels.iter())
                .find(|l| l.common == r.name || classifier::strips::display_name(l) == r.name);
            r.unlikely =
                label.is_some_and(|l| classifier::location::unlikely_at(state, file, method, l));
        }
    });
    let all = rows.len();
    if state.call_detection.hide_unlikely().get() {
        rows.retain(|r| !r.unlikely);
    }
    let left_out = all - rows.len();
    (rows, left_out)
}

/// The rows for the channels now chosen of file `file`, from every model's
/// results in the part `listed`. Reactive.
fn rows(state: AppState, file: u64, listed: Listed) -> Vec<Row> {
    let mut out = Vec::new();
    // V3.0's birds are listed by their boxes once boxes were looked for;
    // before that (an Analyse with BirdNET+ V3.0 alone), by their windows.
    let boxes_apply = boxes::found_for(state, file);

    // Birds: the bird boxes, one row per name. Before BirdNET+ V3.0 has
    // scored the file, the boxes without a name are not called birds.
    let boxes::NamedBoxes {
        mut drawn,
        mut left_out,
    } = boxes::named_boxes(state);
    let named: Vec<(String, (f64, f64))> = (drawn.iter())
        .filter_map(|b| Some((b.name.clone()?, (b.t0, b.t1))))
        .collect();
    drawn.retain(|b| listed.takes(b.t0, b.t1));
    left_out.retain(|b| listed.takes(b.t0, b.t1));
    let mut birds: Vec<Row> = Vec::new();
    for b in drawn.iter() {
        let name = b.label().to_string();
        let group = if b.name.is_none() && !b.scored {
            Group::NotNamed
        } else {
            Group::Birds
        };
        // The named bird's own score; an unnamed box has none.
        let score = b
            .name
            .as_ref()
            .and_then(|n| b.species.iter().find(|(s, _)| s == n))
            .map(|(_, s)| *s);
        match birds.iter_mut().find(|r| r.name == name) {
            Some(r) => {
                r.n += 1;
                if score > r.best {
                    r.best = score;
                    r.show = Some(Show::Box(b.t0, b.t1, b.f0));
                }
            }
            None => birds.push(Row {
                group,
                species: b.name.is_some(),
                name,
                found: String::new(),
                low: 0,
                n: 1,
                best: score,
                below: None,
                below_names_box: false,
                unlikely: false,
                colour: None,
                show: Some(Show::Box(b.t0, b.t1, b.f0)),
                title: String::new(),
            }),
        }
    }
    for r in &mut birds {
        r.found = count(r.n, "box", "boxes");
        r.title = if r.best.is_some() {
            "Go to the box with this bird's highest confidence".to_string()
        } else {
            "Go to the first box".to_string()
        };
    }
    out.extend(birds);
    out.extend(low_birds(&drawn, &left_out));

    // The call detector: bat calls, and noise by kind (only from 96 kHz).
    if state.detected_on() == Some(file) && combined::detector_runs(state, file) {
        let digital = combined::calls_in_modulated(state, file);
        state.call_detection.detected().with(|calls| {
            let mut kinds: Vec<(CallKind, usize, f64, f64)> = Vec::new();
            // Bat calls inside a modulated carrier: one row under Noise.
            let mut in_modulated: Option<(usize, f64, f64)> = None;
            for (i, c) in calls.iter().enumerate() {
                if !listed.takes(c.start_s, c.end_s) {
                    continue;
                }
                if digital.get(i).copied().unwrap_or(false) {
                    match &mut in_modulated {
                        Some(m) => m.0 += 1,
                        None => in_modulated = Some((1, c.start_s, c.end_s)),
                    }
                    continue;
                }
                match kinds.iter_mut().find(|k| k.0 == c.kind) {
                    Some(k) => k.1 += 1,
                    None => kinds.push((c.kind, 1, c.start_s, c.end_s)),
                }
            }
            if let Some((n, t0, t1)) = in_modulated {
                out.push(Row {
                    group: Group::Noise,
                    title: "Go to the first call".to_string(),
                    name: combined::IN_MODULATED.to_string(),
                    species: false,
                    found: count(n, "call", "calls"),
                    low: 0,
                    n,
                    best: None,
                    below: None,
                    below_names_box: false,
                    unlikely: false,
                    colour: None,
                    show: Some(Show::Time(t0, t1)),
                });
            }
            for (kind, n, t0, t1) in kinds {
                let animal = call_class(kind) == BoxClass::Animal;
                let (group, found) = if animal {
                    (Group::Bats, count(n, "call", "calls"))
                } else {
                    (Group::Noise, count(n, "detection", "detections"))
                };
                let name = kind_label(kind).to_string();
                out.push(Row {
                    group,
                    title: if animal {
                        "Go to the first call".to_string()
                    } else {
                        "Go to the first detection".to_string()
                    },
                    name,
                    species: false,
                    found,
                    low: 0,
                    n,
                    best: None,
                    below: None,
                    below_names_box: false,
                    unlikely: false,
                    colour: None,
                    show: Some(Show::Time(t0, t1)),
                });
            }
        });
    }

    let read = crate::channel_choice::measured(state, file);
    // Wind and handling noise.
    let (noise, digital) = classifier::noise_scan::events(state, read).unwrap_or_default();
    for kind in [NoiseKind::Wind, NoiseKind::Handling] {
        let of_kind: Vec<_> = (noise.iter())
            .filter(|e| e.kind == kind && listed.takes(e.start_s, e.end_s))
            .collect();
        let Some(first) = of_kind.first() else {
            continue;
        };
        let n = of_kind.len();
        let found = match kind {
            NoiseKind::Wind => count(n, "stretch", "stretches"),
            NoiseKind::Handling => count(n, "detection", "detections"),
        };
        out.push(Row {
            group: Group::Noise,
            title: match kind {
                NoiseKind::Wind => "Go to the first stretch".to_string(),
                NoiseKind::Handling => "Go to the first detection".to_string(),
            },
            name: classifier::noise_scan::kind_name(kind).to_string(),
            species: false,
            found,
            low: 0,
            n,
            best: None,
            below: None,
            below_names_box: false,
            unlikely: false,
            colour: None,
            show: Some(Show::Time(first.start_s, first.end_s)),
        });
    }

    // Square waves and modulated carriers from electronics.
    for kind in [DigitalKind::SquareWave, DigitalKind::Modulated] {
        let of_kind: Vec<_> = (digital.iter())
            .filter(|e| e.kind == kind && listed.takes(e.start_s, e.end_s))
            .collect();
        let Some(first) = of_kind.first() else {
            continue;
        };
        let n = of_kind.len();
        out.push(Row {
            group: Group::Noise,
            title: "Go to the first detection".to_string(),
            name: classifier::noise_scan::digital_kind_name(kind).to_string(),
            species: false,
            found: count(n, "detection", "detections"),
            low: 0,
            n,
            best: None,
            below: None,
            below_names_box: false,
            unlikely: false,
            colour: None,
            show: Some(Show::Time(first.start_s, first.end_s)),
        });
    }

    // Stretches on a dual-ADC recorder's low-gain ADC: one row per channel.
    let (channels, stretches) =
        classifier::noise_scan::low_gain(state, read).unwrap_or_default();
    for channel in 0..channels {
        let of_channel: Vec<_> = (stretches.iter())
            .filter(|s| s.channel == channel && listed.takes(s.start_s, s.end_s))
            .collect();
        let Some(first) = of_channel.first() else {
            continue;
        };
        let n = of_channel.len();
        out.push(Row {
            group: Group::Noise,
            title: "Go to the first stretch".to_string(),
            name: classifier::noise_scan::low_gain_name(channel, channels),
            species: false,
            found: count(n, "stretch", "stretches"),
            low: 0,
            n,
            best: None,
            below: None,
            below_names_box: false,
            unlikely: false,
            colour: None,
            show: Some(Show::Time(first.start_s, first.end_s)),
        });
    }

    // BattyBirdNET's bats, and BirdNET+ V3.0's other animals and sounds. Its
    // birds have the boxes, while they apply, but those that no box is named
    // after. Before an Analyse, no box has a name yet.
    let boxes_named = boxes::scored_for(state, file);
    for method in combined::methods(state, file) {
        let min = classifier::min_confidence(state, method);
        state.classifier.results().with(|m| {
            let key = (read, method);
            let Some(run) = m.get(&key) else {
                return;
            };
            let s = summary::summarise_where(run, min, |cell| listed.cut(cell));
            let order = classifier::kept_order::colour_order(key, run, min);
            let is_bird = boxes::bird_test(&run.labels);
            let by = method.info().name;
            let birds = match method == Method::BirdNetV3 && boxes_apply {
                true => birds_in_part(run, min, listed, &named),
                false => Vec::new(),
            };
            for (row, sp) in s.species.iter().chain(&s.low).enumerate() {
                let Some(label) = run.labels.get(sp.class as usize) else {
                    continue;
                };
                let bird = method == Method::BirdNetV3 && is_bird(sp.class);
                let low = row >= s.species.len();
                let by_box = bird && boxes_apply;
                let (mut best, mut best_window) = (sp.best, sp.best_window);
                if by_box {
                    // Its windows can have heard it just outside the part only.
                    let here = birds.iter().find(|b| b.0 == sp.class);
                    let Some(&(_, b, w)) = here.filter(|_| !low) else {
                        continue;
                    };
                    (best, best_window) = (b, w);
                    if !takes_bird(&mut out, &label.common, best) {
                        continue;
                    }
                }
                let group = if label.is_sound {
                    Group::Noise
                } else if method == Method::Bats {
                    Group::Bats
                } else if bird {
                    Group::Birds
                } else {
                    Group::OtherAnimals
                };
                let colour = (group == Group::Bats && !low)
                    .then(|| order.iter().position(|&c| c == sp.class))
                    .flatten();
                let no_box = by_box && boxes_named;
                let found = match no_box {
                    true => NO_BOX.to_string(),
                    false => count(sp.windows, "window", "windows"),
                };
                let name = classifier::strips::display_name(label);
                let w = &run.windows[best_window];
                // Where it is heard in the window, if that is known.
                let heard = (w.top.iter().find(|t| t.class == sp.class))
                    .map(|t| summary::heard_times(w, t))
                    .unwrap_or_default();
                let (from, to) = match (heard.first(), heard.last()) {
                    (Some(a), Some(b)) => (a.0, b.1),
                    _ => (w.start_s, w.end_s),
                };
                let title = match (no_box, listed.is_whole()) {
                    (true, true) => {
                        "No bird box has this name. Go to this bird's highest confidence"
                    }
                    (true, false) => {
                        "No bird box in this part has this name. Go to this bird's highest confidence"
                    }
                    (false, _) => "Go to the match with the highest confidence",
                };
                out.push(Row {
                    group,
                    title: title.to_string(),
                    name,
                    species: !label.is_sound,
                    found,
                    // The rows with boxes come first.
                    low: if no_box { 0 } else { sp.low },
                    n: if no_box { 0 } else { sp.windows },
                    best: Some(best),
                    below: low.then_some(min),
                    below_names_box: false,
                    unlikely: false,
                    colour,
                    show: Some(Show::Time(from, to)),
                });
            }
            if s.not_species_windows > 0 {
                let found = count(s.not_species_windows, "window", "windows");
                out.push(Row {
                    group: Group::Noise,
                    title: format!("{by} windows where the top match is not a species"),
                    name: "Noise and other sounds".to_string(),
                    species: false,
                    found,
                    low: 0,
                    n: s.not_species_windows,
                    best: None,
                    below: None,
                    below_names_box: false,
                    unlikely: false,
                    colour: None,
                    show: None,
                });
            }
        });
    }
    out.sort_by(in_order);
    out
}

/// The class, highest confidence and window with it of each bird that BirdNET+
/// V3.0 heard in the part `listed`, at or above the minimum `min`. A window is
/// 3 s long: one that is partly in the part can have heard the bird just before
/// or after it, and then it is not counted. For a window without that time, a
/// box in it with the bird's name (`named`, the boxes of the whole recording)
/// that is outside the part says the same.
fn birds_in_part(
    run: &ClassifierRun,
    min: f32,
    listed: Listed,
    named: &[(String, (f64, f64))],
) -> Vec<(u16, f32, usize)> {
    let mut out: Vec<(u16, f32, usize)> = Vec::new();
    for (i, (w, cell)) in run.windows.iter().zip(run.cells()).enumerate() {
        let is_named = summary::window_kind(run, i, min) == summary::WindowKind::Species;
        if !is_named || !listed.takes(cell.0, cell.1) {
            continue;
        }
        let top = &w.top[0];
        let mut times = summary::heard_times(w, top);
        if times.is_empty() {
            let name = run.label(top).map(|l| l.common.as_str());
            times = (named.iter())
                .filter(|(n, (t0, t1))| {
                    Some(n.as_str()) == name && *t0 < w.end_s && *t1 > w.start_s
                })
                .map(|(_, times)| *times)
                .collect();
        }
        if !times.is_empty() && !times.iter().any(|(t0, t1)| listed.takes(*t0, *t1)) {
            continue;
        }
        match out.iter_mut().find(|b| b.0 == top.class) {
            Some(b) if top.confidence > b.1 => (b.1, b.2) = (top.confidence, i),
            Some(_) => {}
            None => out.push((top.class, top.confidence, i)),
        }
    }
    out
}

/// Under "Found" for a bird without a box.
const NO_BOX: &str = "no box";

/// True when the list needs a row for the bird `name`, which BirdNET+ V3.0
/// names in a window with the confidence `best`, at or above the minimum: none
/// of `rows` is of boxes with that name. A row of a box with less confidence
/// ([`low_birds`]) goes out for it.
fn takes_bird(rows: &mut Vec<Row>, name: &str, best: f32) -> bool {
    let row = (rows.iter()).position(|r| r.group == Group::Birds && r.name == name);
    let Some(row) = row else {
        return true;
    };
    let is_less = rows[row].below.is_some() && rows[row].best.is_none_or(|b| b < best);
    if is_less {
        rows.remove(row);
    }
    is_less
}

/// By group. In each, the rows with the most first, then the low ones, best
/// confidence first: those are the likeliest misses.
fn in_order(a: &Row, b: &Row) -> std::cmp::Ordering {
    let low = |r: &Row| r.below.is_some();
    let by_best = || b.best.unwrap_or(0.0).total_cmp(&a.best.unwrap_or(0.0));
    a.group
        .cmp(&b.group)
        .then(low(a).cmp(&low(b)))
        .then_with(|| if low(a) { by_best() } else { b.n.cmp(&a.n) })
}

/// The best match of the boxes that no bird scored high enough to name
/// ([`boxes::NAME_FROM`]), one row per bird that no other box is named after.
/// Only boxes BirdNET+ V3.0 has scored: until then a box may be something else
/// than a bird ([`Group::NotNamed`]). The birds of `left_out` are listed too:
/// one may be calling at the same time as the other animal.
fn low_birds(drawn: &[boxes::DrawnBox], left_out: &[boxes::DrawnBox]) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::new();
    let unnamed = drawn.iter().filter(|b| b.name.is_none() && b.scored);
    let boxes = unnamed.map(|b| (b, 1)).chain(left_out.iter().map(|b| (b, 0)));
    for (b, n) in boxes {
        let Some((name, score)) = b.species.first() else {
            continue;
        };
        if drawn.iter().any(|o| o.name.as_ref() == Some(name)) {
            continue;
        }
        let show = Some(if n == 0 {
            Show::Time(b.t0, b.t1)
        } else {
            Show::Box(b.t0, b.t1, b.f0)
        });
        match out.iter_mut().find(|r| r.name == *name) {
            Some(r) => {
                r.n += n;
                if Some(*score) > r.best {
                    r.best = Some(*score);
                    r.show = show;
                }
            }
            None => out.push(Row {
                group: Group::Birds,
                name: name.clone(),
                species: true,
                found: String::new(),
                low: 0,
                n,
                best: Some(*score),
                below: Some(boxes::NAME_FROM),
                below_names_box: true,
                unlikely: false,
                colour: None,
                show,
                title: String::new(),
            }),
        }
    }
    for r in &mut out {
        (r.found, r.title) = if r.n == 0 {
            let title = "No box, because BirdNET+ V3.0 names another animal here. Go to this bird's highest confidence";
            (NO_BOX.to_string(), title.to_string())
        } else {
            let title = "Go to this bird's highest confidence";
            (count(r.n, "box", "boxes"), title.to_string())
        };
    }
    out
}

/// The rows listed before "Show all": in each group at most [`LOW_ROWS`] of
/// the low ones.
fn few(rows: &[Row]) -> Vec<Row> {
    let mut low: Option<(Group, usize)> = None;
    rows.iter()
        .filter(|r| {
            if r.below.is_none() {
                return true;
            }
            let n = low.filter(|(g, _)| *g == r.group).map_or(0, |(_, n)| n);
            low = Some((r.group, n + 1));
            n < LOW_ROWS
        })
        .cloned()
        .collect()
}

thread_local! {
    /// The files and channels (and sample rates) Just-Bird has started on by
    /// itself this session: a run the user stopped, or that failed, is not
    /// started again.
    static BOXES_ON_OPEN: std::cell::RefCell<std::collections::HashSet<(MeasuredChannels, u32)>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
}

/// The sound of file `file` has changed: Just-Bird can start on it again.
pub(super) fn sound_changed(file: u64) {
    BOXES_ON_OPEN.with(|b| b.borrow_mut().retain(|(channels, _)| channels.file != file));
}

/// While the tab is open, find the current file's bird boxes with Just-Bird
/// alone (`classifier::find_boxes`), once per file, channels read and sample
/// rate: when its model is on this device, bird boxes apply to the file, the
/// file is at most [`AUTO_ANALYSE_MAX_SECS`] long, it has no boxes yet and
/// nothing else is running. Nothing is downloaded, and no other model runs.
fn boxes_when_open(state: AppState) {
    use crate::state::RightSidebarTab;
    Effect::new(move |_| {
        if state.panels.right_tab().get() != RightSidebarTab::CallDetection {
            return;
        }
        let Some(file) = state.current_file_id_tracked() else {
            return;
        };
        let info = state.library.files().with(|fs| {
            fs.iter()
                .find(|f| f.id == file)
                .map(|f| (f.audio.sample_rate, f.audio.duration_secs, boxes::applies_to(f)))
        });
        let Some((rate, secs, true)) = info else {
            return;
        };
        let stored = state.classifier.downloads().with(|m| {
            m.get(classifier::catalog::JUST_BIRD.id) == Some(&DownloadStatus::Downloaded)
        });
        if !stored
            || secs > AUTO_ANALYSE_MAX_SECS
            || off::sound_is_partial(state)
            || state.classifier.run().with(|r| r.is_busy())
            || boxes::found_for(state, file)
        {
            return;
        }
        let channels = crate::channel_choice::measured(state, file);
        if !BOXES_ON_OPEN.with(|b| b.borrow_mut().insert((channels, rate))) {
            return;
        }
        classifier::find_boxes(state, file);
    });
}

/// True while a model runs on file `file`, whatever method started it.
/// Reactive.
pub(super) fn run_on(state: AppState, file: u64) -> bool {
    state.classifier.run().with(|r| r.busy_file() == Some(file))
}

/// The progress line of the run going on ([`run_on`]). `downloading` is the
/// share of Birds and bats' models downloaded and their total size, while they
/// download. Used in its own section and, for a run started under another
/// method, in every other section, which shows its own runs in its own words.
/// Reactive.
pub(super) fn run_progress(state: AppState, downloading: Option<(f64, u64)>) -> Busy {
    let stage = state.classifier.combined_stage().get();
    let run = state.classifier.run().get();
    let longest = match (stage, &run) {
        (Some((file, ..)), _) => longest_progress(state, file),
        (None, RunStatus::FindingBoxes { .. }) => {
            format!("Finding sounds with BirdBox: {}", percent(1.0))
        }
        (None, RunStatus::Running { method, .. } | RunStatus::LoadingModel { method, .. }) => {
            format!("Analysing with {}: {}", method.info().name, percent(1.0))
        }
        _ => String::new(),
    };
    let (text, done) = match (downloading, &run, stage) {
        // Just-Bird on its own, started by opening the tab.
        (None, RunStatus::FindingBoxes { fraction, .. }, _) => match fraction {
            Some(f) => (
                format!("Finding sounds with BirdBox: {}", percent(*f)),
                Some(*f),
            ),
            // While the model loads.
            None => ("Finding sounds with BirdBox\u{2026}".to_string(), None),
        },
        (Some((fr, total)), _, _) => (downloading_text("models", fr, total), Some(fr)),
        (
            None,
            RunStatus::Running {
                method,
                fraction,
                naming_boxes,
                finding_boxes,
                ..
            },
            Some((_, i, n)),
        ) => {
            let what = if *finding_boxes {
                FINDING_BOXES.to_string()
            } else if *naming_boxes {
                "naming the sounds".to_string()
            } else {
                method.info().name.to_string()
            };
            (
                format!("Step {} of {n}, {what}: {}", i + 1, percent(*fraction)),
                Some(*fraction),
            )
        }
        (None, RunStatus::LoadingModel { method, .. }, Some((_, i, n))) => (
            format!(
                "Step {} of {n}, loading {}\u{2026}",
                i + 1,
                method.info().name
            ),
            None,
        ),
        // A method's own Analyse, seen from another method's section.
        (None, RunStatus::Running { method, fraction, .. }, None) => (
            format!("Analysing with {}: {}", method.info().name, percent(*fraction)),
            Some(*fraction),
        ),
        (None, RunStatus::LoadingModel { method, .. }, None) => {
            (format!("Loading {}\u{2026}", method.info().name), None)
        }
        (None, RunStatus::Rescoring { scope, .. }, _) => {
            (format!("Relabelling for {}\u{2026}", scope.label()), None)
        }
        _ => ("Loading\u{2026}".to_string(), None),
    };
    Busy {
        longest: longer(longest, text.clone()),
        text,
        done,
    }
}

const FINDING_BOXES: &str = "finding sounds with BirdBox";

/// The longest text that an Analyse of file `file` has in [`run_progress`].
/// Reactive.
fn longest_progress(state: AppState, file: u64) -> String {
    let stages = combined::stages(state, file);
    let n = stages.len();
    (stages.into_iter())
        .map(|s| match s.boxes {
            true => format!("Step {n} of {n}, {FINDING_BOXES}: {}", percent(1.0)),
            false => format!("Step {n} of {n}, loading {}\u{2026}", s.choice.method().info().name),
        })
        .fold(String::new(), longer)
}

/// [`run_progress`] for another method's section: a run of Birds and bats
/// (its scan, or the sounds found when the tab opens) says so first, since
/// the method drop-down shows another method. Reactive.
pub(super) fn other_run_progress(state: AppState) -> Busy {
    let busy = run_progress(state, None);
    let ours = state.classifier.combined_stage().with(|s| s.is_some())
        || state
            .classifier
            .run()
            .with(|r| matches!(r, RunStatus::FindingBoxes { .. }));
    if !ours {
        return busy;
    }
    let named = |text: String| {
        let mut chars = text.chars();
        let rest: String = chars
            .next()
            .map(|c| c.to_lowercase().chain(chars).collect())
            .unwrap_or_default();
        let name = super::method_name(crate::state::DetectionMethod::Combined);
        format!("{name}, {rest}")
    };
    Busy {
        text: named(busy.text),
        longest: named(busy.longest),
        done: busy.done,
    }
}

/// The confidences in force, below which a match is low: BirdNET+ V3.0's, the
/// one that names a bird box, and BattyBirdNET's, the last two where they
/// apply.
fn min_confidences(state: AppState, file: u64) -> String {
    let min = |m| classifier::min_confidence(state, m);
    let mut out = format!("Min confidence {:.2}", min(Method::BirdNetV3)).replace(' ', NBSP);
    let mut add = |of: &str, min: f32| {
        out.push_str(", ");
        out.push_str(&format!("{of} {min:.2}").replace(' ', NBSP));
    };
    for stage in combined::stages(state, file) {
        if stage.boxes {
            add("bird box names", boxes::NAME_FROM);
        }
        if stage.choice.method() == Method::Bats {
            add("bats", min(Method::Bats));
        }
    }
    out
}

/// The line can break after a comma only.
const NBSP: &str = "\u{a0}";

/// What the numbers under "Found" count, with the length of each model's windows.
fn found_help(state: AppState, file: u64) -> String {
    let windows: Vec<String> = (combined::methods(state, file).into_iter())
        .map(|m| format!("{} for {}", summary::step_text(m.window_secs()), m.info().name))
        .collect();
    format!(
        "Boxes, calls, or windows where the species is the top match. A window is {}.",
        windows.join(" and ")
    )
}

fn show(state: AppState, s: Show) {
    match s {
        Show::Time(t0, t1) => {
            super::rows::show_window(state, t0, t1);
            state.call_detection.selected_window().set(None);
        }
        Show::Box(t0, t1, f0) => {
            super::rows::show_window(state, t0, t1);
            state.call_detection.selected_window().set(None);
            state.call_detection.picked_box().set(Some((t0, f0)));
        }
    }
}

/// How much of what the list is of has been analysed.
#[derive(Clone, Copy, PartialEq)]
enum Read {
    All,
    /// A part of it.
    Some,
    /// None of it, but another part of the recording.
    Elsewhere,
    Nothing,
}

/// Reactive.
fn read_of(state: AppState, file: u64, listed: Listed) -> Read {
    let all = match listed {
        // Also after an Analyse of the whole recording that was stopped.
        Listed::Part(from, to) => combined::part_done(state, file, (from, to)),
        _ => false,
    };
    if all || combined::analysed(state, file) {
        return Read::All;
    }
    let scans = combined::scans(state, file);
    let done = (scans.sets().iter()).any(|set| combined::models_done(state, file, *set));
    let length = classifier::parts::Length::of(state, file);
    match (listed, length) {
        (Listed::Part(from, to), Some(length))
            if !scans.sets().is_empty() && !scans.has_some_of(length.span((from, to))) =>
        {
            Read::Elsewhere
        }
        _ if !done => Read::Nothing,
        _ => Read::Some,
    }
}

/// "Download BirdNET+ V3.0" under the live results, while the model is not on
/// this device.
fn live_download(state: AppState) -> impl IntoView {
    let choice = classifier::catalog::ModelChoice::BirdNetV3;
    let files = model_files(Method::BirdNetV3);
    let size: u64 = files.iter().map(|f| f.size).sum();
    let status = Memo::new(move |_| {
        (state.classifier.downloads()).with(|m| combined_status(m, &files))
    });
    move || match status.get() {
        DownloadStatus::NotDownloaded | DownloadStatus::Failed(_) => Some(
            view! {
                <div class="cd-notes">
                    <button class="psd-btn" on:click=move |_| classifier::download(state, choice)>
                        {format!("Download BirdNET+ V3.0 ({})", mb(size))}
                    </button>
                </div>
            }
            .into_any(),
        ),
        DownloadStatus::Downloading { fraction } => {
            Some(download_progress(downloading_text("BirdNET+ V3.0", fraction, size), fraction).into_any())
        }
        _ => None,
    }
}

#[component]
pub(super) fn CombinedSection() -> impl IntoView {
    let state = expect_context::<AppState>();
    search_when_open(state, true);
    classifier::noise_scan::scan_when_shown(state);
    classifier::sound_boxes::measure_when_shown(state);
    classifier::refresh_downloads(state);
    boxes_when_open(state);
    let settings_open = RwSignal::new(false);
    let current_file = Memo::new(move |_| state.current_file_id_tracked());
    let files = Memo::new(move |_| {
        current_file
            .get()
            .map(|f| combined::files(state, f))
            .unwrap_or_default()
    });
    let status = Memo::new(move |_| {
        let f = files.get();
        state
            .classifier
            .downloads()
            .with(|m| combined_status(m, &f))
    });
    // Any run on this file, so Stop stays in reach for one started under
    // another method.
    let busy = move || current_file.get().is_some_and(|f| run_on(state, f));

    // A new BattyBirdNET region relabels this file's bat results from the
    // stored embeddings, as for BattyBirdNET on its own.
    let bat_scope = Memo::new(move |_| classifier::bat_pick::bat_scope(state));
    Effect::new(move |_| {
        let region = bat_scope.get();
        let Some(file) = current_file.get() else {
            return;
        };
        let have = state.classifier.results().with(|m| {
            m.get(&classifier::run_key(state, file, Method::Bats))
                .filter(|r| !r.windows.is_empty())
                .and_then(|r| r.region)
        });
        if have.is_some_and(|h| h != region)
            && !state.classifier.run().with_untracked(|r| r.is_busy())
        {
            if let Err(error) = classifier::rescore(state, file, region) {
                state.classifier.run().set(RunStatus::Failed {
                    file_id: file,
                    method: Method::Bats,
                    error,
                });
            }
        }
    });
    let analysed = Memo::new(move |_| {
        current_file
            .get()
            .is_some_and(|f| combined::analysed(state, f))
    });

    let part = listed();
    // Not for each step of a part that moves: the buttons are made again.
    let part_chosen = Memo::new(move |_| matches!(part.get(), Listed::Part(..)));
    // "Analyse this part" has nothing left to do.
    let part_done = Memo::new(move |_| match (part.get(), current_file.get()) {
        (Listed::Part(from, to), Some(file)) => combined::part_done(state, file, (from, to)),
        _ => false,
    });
    let whole_done = Memo::new(move |_| {
        current_file
            .get()
            .is_some_and(|f| combined::models_done(state, f, None))
    });
    let duration = Memo::new(move |_| {
        let file = current_file.get()?;
        let of = |fs: &Vec<crate::state::LoadedFile>| {
            (fs.iter().find(|f| f.id == file)).map(|f| f.audio.duration_secs)
        };
        state.library.files().with(of)
    });
    let progress = Memo::new(move |_| {
        let downloading = match status.get() {
            DownloadStatus::Downloading { fraction } => {
                Some((fraction, files.get().iter().map(|f| f.size).sum()))
            }
            _ => None,
        };
        busy().then(|| run_progress(state, downloading))
    });
    let longest = Memo::new(move |_| {
        (current_file.get())
            .map(|f| longest_progress(state, f))
            .unwrap_or_default()
    });
    // An Analyse of the whole recording. The button for a part goes when it is
    // pressed, not when it ends.
    let runs_whole = Memo::new(move |_| {
        let stage = state.classifier.combined_stage().get();
        stage.is_some_and(|s| Some(s.0) == current_file.get())
            && state.classifier.run_part().get().is_none()
    });
    let primary = move || {
        let Some(file) = current_file.get() else {
            return no_recording(state).into_any();
        };
        let missing: u64 = state.classifier.downloads().with(|m| {
            files
                .get()
                .iter()
                .filter(|f| m.get(f.id) != Some(&DownloadStatus::Downloaded))
                .map(|f| f.size)
                .sum()
        });
        match status.get() {
            DownloadStatus::Unknown => view! { <div class="detection-status"></div> }.into_any(),
            DownloadStatus::NotDownloaded | DownloadStatus::Failed(_) => view! {
                <OffButton
                    class="sidebar-btn detection-primary-btn"
                    // It analyses the recording after the download.
                    off=Signal::derive(move || off::analyse(state))
                    on_press=Callback::new(move |_| combined::run(state, file, None))
                >{format!("Download models ({})", mb(missing))}</OffButton>
                <div class="detection-status-note">"Runs on this device, not on a server."</div>
            }
            .into_any(),
            // Also after a Stop: the download goes on.
            DownloadStatus::Downloading { fraction } => {
                let total: u64 = files.get().iter().map(|f| f.size).sum();
                download_progress(downloading_text("models", fraction, total), fraction).into_any()
            }
            DownloadStatus::Downloaded => {
                let first = !analysed.get();
                // A recording that is analysed to its end has no part left.
                let part_left = part_chosen.get() && !whole_done.get() && !runs_whole.get();
                view! {
                    <div class="cd-analyse">
                        <OffButton
                            class=if first { "sidebar-btn detection-primary-btn" } else { "psd-btn cd-again-btn" }
                            off=Signal::derive(move || off::analyse(state))
                            on_press=Callback::new(move |_| combined::run(state, file, None))
                        >{match (part_left, first) {
                            (true, _) => "Analyse whole file",
                            (false, true) => "Analyse",
                            (false, false) => "Analyse again",
                        }}</OffButton>
                        {part_left.then(|| view! {
                            <OffButton
                                class="psd-btn cd-again-btn"
                                off=Signal::derive(move || {
                                    off::analyse(state)
                                        .or_else(|| part_done.get().then_some(Off::PartAnalysed))
                                })
                                on_press=Callback::new(move |_| {
                                    if let Listed::Part(from, to) = part.get_untracked() {
                                        combined::run(state, file, Some((from, to)));
                                    }
                                })
                            >"Analyse this part"</OffButton>
                        })}
                    </div>
                }
                .into_any()
            }
        }
    };

    let error = move || {
        let file = current_file.get()?;
        if busy() {
            return None;
        }
        match state.classifier.run().get() {
            // Not of a model on its own that Birds and bats does not use.
            RunStatus::Failed {
                file_id,
                method,
                error,
            } if file_id == file && combined::methods(state, file).contains(&method) => Some(view! {
                <div class="cd-notes">
                    <div class="detection-error">{format!("{}: {error}", method.info().name)}</div>
                </div>
            }),
            // Just-Bird on its own, started by opening the tab: not started
            // again for this file this session (`boxes_when_open`).
            RunStatus::FindingBoxesFailed { file_id, error } if file_id == file => Some(view! {
                <div class="cd-notes">
                    <div class="detection-error">{format!("BirdBox: {error}")}</div>
                </div>
            }),
            _ => None,
        }
    };

    let read = Memo::new(move |_| {
        current_file
            .get()
            .map_or(Read::Nothing, |f| read_of(state, f, part.get()))
    });
    // How much of the recording is being analysed, or has results. After a
    // Stop, that some of what is listed has none.
    let coverage_notes = Memo::new(move |_| {
        let (file, length) = (current_file.get()?, duration.get()?);
        // Not a model on its own that Birds and bats does not use.
        let is_own = |f, m| f == file && combined::methods(state, file).contains(&m);
        let (runs, failed) = state.classifier.run().with(|r| {
            let failed = matches!(r, RunStatus::Failed { file_id, method, .. } if is_own(*file_id, *method));
            (r.analysing().is_some_and(|(f, m)| is_own(f, m)), failed)
        });
        if runs {
            let part = state.classifier.run_part().get();
            return Some(coverage::analysing(part, length).into_iter().collect());
        }
        let listed = part.get();
        let of_part = match listed {
            Listed::Part(from, to) => Some((from, to)),
            _ => None,
        };
        let facts = coverage::Facts {
            unread: read.get() == Read::Elsewhere,
            stopped: !failed && combined::part_way(state, file, of_part),
            played: false,
        };
        let done = combined::times_done(state, file);
        Some(coverage::results(&done, length, listed, facts))
    });
    let covered = move || {
        let notes = coverage_notes.get().filter(|n| !n.is_empty())?;
        let notes: Vec<_> = notes.into_iter().map(Coverage::view).collect();
        Some(view! { <div class="cd-notes">{notes}</div> })
    };

    // Birds unlikely at the place, among BirdNET+ V3.0's.
    let v3_results = Memo::new(move |_| {
        current_file.get().is_some_and(|f| {
            let key = classifier::run_key(state, f, Method::BirdNetV3);
            (state.classifier.results()).with(|m| m.get(&key).is_some_and(|r| !r.windows.is_empty()))
        })
    });
    keep_location_list(state, Method::BirdNetV3, current_file, v3_results);
    // For the live mic: the birds it hears now, and all it has heard. The list
    // goes on while another file is open.
    Effect::new(move |_| {
        live_embedding::set_user(state, live_embedding::BIRDS_LIST, state.sound_in());
    });
    on_cleanup(move || live_embedding::set_user(state, live_embedding::BIRDS_LIST, false));
    let live = move || {
        state.mic_shown().then(|| view! {
            <LiveView method=Method::BirdNetV3 current_file=current_file />
            {live_download(state)}
        })
    };

    // The models it uses on this file: the call detector from 96 kHz.
    let facts = move || {
        let mut f = Vec::new();
        if let Some(file) = current_file.get() {
            if combined::detector_runs(state, file) {
                f.push("Bat call detector".to_string());
            }
            for s in combined::stages(state, file) {
                let name = s.choice.method().info().name;
                f.push(if s.boxes {
                    format!("{name} with BirdBox")
                } else {
                    name.to_string()
                });
            }
            f.push(min_confidences(state, file));
            if v3_results.get() || state.mic_shown() {
                f.extend(place_fact(state, Method::BirdNetV3, Some(file)));
            }
        }
        f
    };

    let settings = move || {
        settings_open.get().then(|| {
            view! {
                <div class="cd-settings">
                    {place_rows(state, Method::BirdNetV3, current_file, v3_results)}
                    <crate::components::overlay_row::OverlayRow
                        overlay=crate::overlays::Overlay::Detections
                        no_settings=true
                        no_keep=true
                    />
                </div>
            }
        })
    };

    let help = Memo::new(move |_| {
        (current_file.get())
            .map(|f| found_help(state, f))
            .unwrap_or_default()
    });
    let with_hidden = Memo::new(move |_| {
        current_file
            .get()
            .map(|f| placed_rows(state, f, part.get()))
            .unwrap_or_default()
    });
    let all_rows = Memo::new(move |_| with_hidden.with(|r| r.0.clone()));
    let hidden_note = move || {
        let n = with_hidden.with(|r| r.1);
        (n > 0).then(|| view! {
            <div class="cd-notes"><div class="detection-status-note">{hidden_birds(n)}</div></div>
        })
    };
    let head_fact = move || {
        let r = all_rows.get();
        // Species are named only by an Analyse; before one, the detector's
        // calls are listed without a count of species.
        let species = r.iter().filter(|r| r.species && r.below.is_none()).count();
        if r.is_empty() || (species == 0 && read.get() != Read::All) {
            String::new()
        } else {
            let low = r.iter().filter(|r| r.below.is_some()).count();
            let species = count(species, "species", "species");
            if low > 0 {
                format!("{species}, {low} low")
            } else {
                species
            }
        }
    };
    // Bird boxes from Just-Bird on its own, and no Analyse yet: what an
    // Analyse adds to the list.
    let analyse_adds = move || {
        let file = current_file.get()?;
        let named = boxes::scored_for(state, file);
        // Not while Just-Bird runs (Stop is shown in place of Analyse), and
        // not once Analyse was pressed, even if it stopped or failed.
        let asked = combined::asked(state, file);
        if busy() || asked || analysed.get() || named || !boxes::found_for(state, file) {
            return None;
        }
        let text = if combined::detector_runs(state, file) {
            "Analyse to name the sounds and find bats and other animals."
        } else {
            "Analyse to name the sounds and find other animals."
        };
        Some(view! { <div class="cd-notes"><div class="detection-status-note">{text}</div></div> })
    };
    // Under the results and Keep, once the recording has them.
    let any_rows = Memo::new(move |_| !all_rows.with(Vec::is_empty));
    let heard = move |after: bool| {
        move || (any_rows.get() == after).then(|| view! {
            <crate::components::birds_heard::HeardSection />
        })
    };
    let show_all = RwSignal::new(false);
    let list = move || {
        let rows = all_rows.get();
        if rows.is_empty() {
            // While a model runs, the busy row above says what is coming.
            if busy() || current_file.get().is_none() {
                return ().into_any();
            }
            return view! {
                <div class="cd-notes"><div class="detection-status-note">
                    {move || match (read.get(), part.get().is_whole()) {
                        (Read::All, true) => "No birds, bats or other sounds found in this recording.",
                        (Read::All, false) => "No birds, bats or other sounds found in this part.",
                        (Read::Some, _) => "No birds, bats or other sounds found in the analysed part.",
                        (Read::Elsewhere | Read::Nothing, _) => part.get().analyse_text(),
                    }}
                </div></div>
            }
            .into_any();
        }
        let all = rows.len();
        let short = few(&rows);
        let more = short.len() < all;
        let rows = if show_all.get() { rows } else { short };
        // The bats' names start at one place, with and without a colour.
        let coloured = rows.iter().any(|r| r.colour.is_some());
        let mut body = Vec::new();
        let mut last = None;
        for r in rows {
            if last != Some(r.group) {
                last = Some(r.group);
                body.push(
                    view! {
                        <tr class="cd-group-row">
                            <th colspan="3">{r.group.title()}<span class=r.group.box_marker()></span></th>
                        </tr>
                    }
                    .into_any(),
                );
            }
            let target = r.show;
            body.push(view! {
                <tr
                    class=if r.below.is_some() { "detection-row detection-row-other" } else { "detection-row" }
                    title=r.title.clone()
                    on:click=move |_| if let Some(s) = target { show(state, s) }
                >
                    <td class="detection-col-kind">
                        <span class="cd-name-line">
                            {(coloured && r.group == Group::Bats).then(|| match r.colour {
                                Some(slot) => species_swatch(Some(slot)).into_any(),
                                None => no_swatch().into_any(),
                            })}
                            <span>{r.name.clone()}</span>
                            {r.unlikely.then(unlikely_flag)}
                        </span>
                    </td>
                    <td class="detection-col-num">
                        {r.found.clone()}
                        {(r.low > 0).then(|| view! {
                            <div class="cd-also-low" title="Windows where this species is the best match, below the minimum confidence">
                                {r.low} " " <span class="low-tag">"low"</span>
                            </div>
                        })}
                    </td>
                    <td class="detection-col-num">
                        {r.below.map(|from| if r.below_names_box {
                            low_for(format!("Below {from:.2}, the minimum for naming a box")).into_any()
                        } else {
                            low_before().into_any()
                        })}
                        {r.best.map_or_else(|| "\u{2013}".to_string(), |b| summary::confidence_text(b, r.below.unwrap_or(0.0)))}
                    </td>
                </tr>
            }.into_any());
        }
        view! {
            <div class="cd-found">
                <table class="detection-table cd-list">
                    <thead>
                        <tr>
                            <th></th>
                            <th class="detection-col-num" title=move || help.get()>"Found"</th>
                            <th class="detection-col-num" title="Highest confidence">"Conf."</th>
                        </tr>
                    </thead>
                    <tbody>
                        {body}
                        {more.then(|| view! {
                            <tr>
                                <td class="cd-more" colspan="3">
                                    <button class="detection-link-btn" on:click=move |_| show_all.update(|v| *v = !*v)>
                                        {if show_all.get() { "Show less".to_string() } else { format!("Show all ({all})") }}
                                    </button>
                                </td>
                            </tr>
                        })}
                    </tbody>
                </table>
            </div>
        }
        .into_any()
    };

    // The credits each model's licence asks for.
    let show_credits_v3 = RwSignal::new(false);
    let show_credits_bats = RwSignal::new(false);
    let model_status = move |m: Method| {
        Memo::new(move |_| {
            state
                .classifier
                .downloads()
                .with(|d| combined_status(d, &model_files(m)))
        })
    };
    let v3_status = model_status(Method::BirdNetV3);
    let bats_status = model_status(Method::Bats);
    let size = |m: Method| model_files(m).iter().map(|f| f.size).sum::<u64>();
    let models = move || {
        let methods = current_file
            .get()
            .map(|f| combined::methods(state, f))
            .unwrap_or_default();
        methods
            .into_iter()
            .map(|m| {
                if m == Method::Bats {
                    model_line(state, m, size(m), bats_status, show_credits_bats).into_any()
                } else {
                    model_line(state, m, size(m), v3_status, show_credits_v3).into_any()
                }
            })
            .collect::<Vec<_>>()
    };

    view! {
        <div class="cd-classifier">
            {action_block(state, settings_open, primary, facts, progress, longest)}
            {error}
            {covered}
            {settings}
            {live}
            {heard(false)}
            <div class="cd-section cd-recording" style:display=move || current_file.get().is_none().then_some("none")>
                {move || section_head(part.get().heading(), head_fact, || "Named species, and matches whose confidence is too low for a name (low)".to_string())}
                {list}
                {hidden_note}
                {move || (!all_rows.get().is_empty()).then(analyse_adds)}
            </div>
            {super::combined_annotate::annotate_fold(state, part)}
            {heard(true)}
            {accuracy_note()}
            {models}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(group: Group, name: &str, n: usize, best: f32, below: Option<f32>) -> Row {
        Row {
            group,
            name: name.to_string(),
            species: true,
            found: String::new(),
            low: 0,
            n,
            best: Some(best),
            below,
            below_names_box: false,
            unlikely: false,
            colour: None,
            show: None,
            title: String::new(),
        }
    }

    fn drawn(t0: f64, name: Option<&str>, species: &[(&str, f32)]) -> boxes::DrawnBox {
        boxes::DrawnBox {
            t0,
            t1: t0 + 1.0,
            f0: 2000.0,
            f1: 4000.0,
            confidence: 0.5,
            name: name.map(str::to_string),
            species: species.iter().map(|&(n, s)| (n.to_string(), s)).collect(),
            scored: true,
        }
    }

    #[test]
    fn low_rows_come_last_in_their_group_and_only_the_best_are_listed_first() {
        let mut rows = vec![row(Group::Bats, "bat", 1, 0.9, None)];
        for i in 0..LOW_ROWS + 2 {
            // The more windows, the lower the confidence.
            let best = 0.2 - 0.01 * i as f32;
            rows.push(row(Group::Birds, &format!("low {i}"), i + 5, best, Some(0.25)));
        }
        rows.push(row(Group::Birds, "one", 1, 0.9, None));
        rows.push(row(Group::Birds, "three", 3, 0.4, None));
        rows.push(row(Group::Bats, "low bat", 1, 0.1, Some(0.25)));
        rows.sort_by(in_order);
        let names: Vec<_> = few(&rows).into_iter().map(|r| r.name).collect();
        assert_eq!(
            names,
            ["three", "one", "low 0", "low 1", "low 2", "low 3", "low 4", "bat", "low bat"]
        );
    }

    /// BirdNET+ V3.0 names a bird in a window from the minimum confidence, 0.25,
    /// and a box from 0.35.
    #[test]
    fn a_bird_that_no_box_is_named_after_is_listed() {
        let mut rows = vec![
            row(Group::Birds, "Robin", 2, 0.6, None),
            row(Group::Birds, "Wren", 1, 0.3, Some(boxes::NAME_FROM)),
            row(Group::Birds, "Raven", 1, 0.1, Some(boxes::NAME_FROM)),
        ];
        // Named by a box, and with more confidence in a window without one.
        assert!(!takes_bird(&mut rows, "Robin", 0.8));
        // The box's own window.
        assert!(!takes_bird(&mut rows, "Wren", 0.3));
        assert_eq!(rows.len(), 3);
        assert!(takes_bird(&mut rows, "Dunnock", 0.3));
        // Heard elsewhere than in the box.
        assert!(takes_bird(&mut rows, "Raven", 0.7));
        let left: Vec<_> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(left, ["Robin", "Wren"]);
    }

    #[test]
    fn a_bird_heard_just_outside_the_part_is_not_listed_in_it() {
        let label = |common: &str| classifier::SpeciesLabel {
            scientific: common.into(),
            common: common.into(),
            is_species: true,
            is_sound: false,
        };
        let labels = vec![label("Robin"), label("Wren"), label("Dunnock")];
        let mut run = ClassifierRun::empty(
            Method::BirdNetV3,
            None,
            &classifier::catalog::BIRDNET_V3,
            None,
            48_000,
            labels.into(),
            3.0,
        );
        // Each window is 3 s. It heard the bird in the thirds of a second
        // that have a bit in `heard`, or does not know when.
        let mut add = |start: f64, class: u16, confidence: f32, heard: u16| {
            let mut top = classifier::Score::new(class, confidence);
            top.heard = heard;
            run.insert_reading(&mut Vec::new(), start, start + 3.0, vec![top], &[]);
        };
        add(6.0, 0, 0.6, 0b11);
        add(9.0, 0, 0.4, 0b11);
        add(12.0, 1, 0.5, 0);
        add(15.0, 2, 0.5, 0);
        // A box of the wren, in its window.
        let named = [("Wren".to_string(), (14.0, 14.5))];
        let birds = |from: f64, to: f64| {
            let mut found = birds_in_part(&run, 0.25, Listed::Part(from, to), &named);
            found.sort_by_key(|b| b.0);
            found
        };
        // Heard from 6 to 6.7 s, and in the window after that.
        assert_eq!(birds(7.0, 8.0), []);
        assert_eq!(birds(6.5, 8.0), [(0, 0.6, 0)]);
        assert_eq!(birds(7.0, 9.5), [(0, 0.4, 1)]);
        // Only its box says when it calls.
        assert_eq!(birds(12.0, 13.0), []);
        assert_eq!(birds(12.0, 14.2), [(1, 0.5, 2)]);
        // Nothing does.
        assert_eq!(birds(15.0, 15.5), [(2, 0.5, 3)]);
        let all = birds_in_part(&run, 0.25, Listed::WholeRecording, &named);
        assert_eq!(all, [(0, 0.6, 0), (1, 0.5, 2), (2, 0.5, 3)]);
        // Below the minimum.
        assert_eq!(birds_in_part(&run, 0.7, Listed::WholeRecording, &named), []);
    }

    #[test]
    fn a_box_without_a_name_lists_its_best_bird_as_low() {
        let all = [
            drawn(0.0, Some("Robin"), &[("Robin", 0.6)]),
            // Named by another box already.
            drawn(2.0, None, &[("Robin", 0.3)]),
            drawn(4.0, None, &[("Wren", 0.1), ("Dunnock", 0.08)]),
            drawn(6.0, None, &[("Wren", 0.2)]),
            drawn(8.0, None, &[]),
            // Not scored by an Analyse yet, only while playing.
            boxes::DrawnBox {
                scored: false,
                ..drawn(10.0, None, &[("Raven", 0.3)])
            },
        ];
        let rows = low_birds(&all, &[]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "Wren");
        assert_eq!(rows[0].found, "2 boxes");
        assert_eq!(rows[0].best, Some(0.2));
        assert!(matches!(rows[0].show, Some(Show::Box(t0, ..)) if t0 == 6.0));
    }

    #[test]
    fn the_bird_of_a_box_that_is_left_out_is_listed_without_a_box() {
        let all = [
            drawn(0.0, Some("Robin"), &[("Robin", 0.6)]),
            drawn(4.0, None, &[("Wren", 0.1)]),
        ];
        let left_out = [
            drawn(2.0, None, &[("Robin", 0.3)]),
            drawn(6.0, None, &[("Wren", 0.2)]),
            drawn(8.0, None, &[("Dunnock", 0.3)]),
            drawn(9.0, None, &[]),
        ];
        let rows = low_birds(&all, &left_out);
        let found: Vec<_> = (rows.iter())
            .map(|r| (r.name.as_str(), r.found.as_str(), r.best, r.show))
            .collect();
        assert_eq!(
            found,
            [
                ("Wren", "1 box", Some(0.2), Some(Show::Time(6.0, 7.0))),
                ("Dunnock", "no box", Some(0.3), Some(Show::Time(8.0, 9.0))),
            ]
        );
    }
}
