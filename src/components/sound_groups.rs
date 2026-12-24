//! The "Sound groups" row above the spectrogram and its controls in the
//! Call detection tab: the windows of the current file's classifier run,
//! grouped by how alike their embeddings are (`crate::classifier::
//! sound_groups`).
//!
//! The grouping is worked out off the reactive path and cached:
//!
//! - per file, channels read and method, the reduced embeddings (the slow
//!   step, about `2 * windows * 1,024 * 10` multiply-adds per round) and the
//!   number of windows they cover;
//! - per number of groups, the k-means result on those (fast), so switching
//!   between 2, 3 and 4 groups answers at once.
//!
//! While a run is going, the reduction is redone at most once a second, and
//! no more often than every ten times its last duration, so a long file does
//! not hold up the page. When the run ends it is redone straight away.
//!
//! Readings the live view adds while the file plays count as a run going,
//! until playback stops (`ClassifierState::live_filling`).
//!
//! Quiet windows (`crate::classifier::quiet`) are left out of the grouping.
//! Their check needs the file's frame levels, measured once per file, channels
//! read and method by reading the whole file in pieces (streamed files too)
//! after the run has stopped, and cached. During a run the quiet check is used
//! only if the levels are already cached (a rerun); otherwise every window is
//! grouped until the run stops.
//!
//! The group hints ("mostly Gentoo Penguin") are not cached: a BattyBirdNET
//! rescore changes the top classes but not the embeddings.

use crate::classifier::quiet::{self, FrameLevels, LevelMeter, FRAMES_PER_WINDOW};
use crate::classifier::sound_groups::{
    self as sg, GroupTop, Grouping, Reduced, GROUP_CHOICES, GROUP_COLOURS,
};
use crate::classifier::strips::{display_name, ScoreRow, ScoreRowKind};
use crate::classifier::summary::time_amount;
use crate::classifier::{run_key, ClassifierRun, Method, RunKey, RunStatus};
use crate::state::store_fields::*;
use crate::state::{AppState, ClassifierStateStoreFields};
use leptos::prelude::*;
use leptos::task::spawn_local;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// The cached grouping work for one run.
struct Entry {
    /// Windows the reduction covers.
    windows: usize,
    /// [`fingerprint`] of the embeddings it was made from.
    first: u64,
    /// Per window (`windows` of them), whether it is quiet and left out.
    quiet: Rc<Vec<bool>>,
    /// The quiet check was made (or could not be: the file's audio was
    /// gone). False while a run goes on with no levels cached yet.
    quiet_checked: bool,
    reduced: Rc<Reduced>,
    /// Per number of groups: the grouping, `None` with too few windows.
    groupings: HashMap<usize, Option<Rc<Grouping>>>,
    /// How long the reduction took, in ms.
    took_ms: f64,
    /// When it finished (`Date.now()`, ms).
    done_at: f64,
}

/// The frame levels of a file's channels for one method, and the file length
/// they cover.
struct Levels {
    total_samples: u64,
    /// `None` when the file could not be found.
    levels: Option<Rc<FrameLevels>>,
}

thread_local! {
    static CACHE: RefCell<HashMap<RunKey, Entry>> = RefCell::new(HashMap::new());
    static LEVELS: RefCell<HashMap<RunKey, Levels>> = RefCell::new(HashMap::new());
    /// Notified when a grouping is added to the cache.
    static UPDATED: ArcTrigger = ArcTrigger::new();
    /// A reduction or grouping is being worked out.
    static BUSY: Cell<bool> = const { Cell::new(false) };
    /// The run a delayed reduction is waiting for (while it goes on).
    static WAITING: Cell<Option<RunKey>> = const { Cell::new(None) };
}

/// Forget file `file`'s clusters and levels.
pub fn forget_file(file: u64) {
    CACHE.with(|c| c.borrow_mut().retain(|(c, _), _| c.file != file));
    LEVELS.with(|l| l.borrow_mut().retain(|(c, _), _| c.file != file));
}

/// Shortest gap between reductions while a run is going, in ms.
const RUN_GAP_MS: f64 = 1000.0;

/// A cheap check that the embeddings are the ones a cache entry was made
/// from: a hash of the first window's values and the run's step between
/// window starts. A rerun on the same file with the same method and step
/// gives the same embeddings in the same order, so this only changes when
/// the audio, the model or the step does. (Runs with different steps share
/// their first windows, but not the order of the windows after them.)
fn fingerprint(embeddings: &[f32], len: usize, step_secs: f64) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ step_secs.to_bits();
    for v in embeddings.iter().take(len) {
        h ^= u64::from(v.to_bits());
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn now_ms() -> f64 {
    js_sys::Date::now()
}

/// Windows with embeddings for `key`, and their fingerprint. Reactive.
fn embedded(state: AppState, key: RunKey) -> (usize, u64) {
    let len = key.1.embedding_len();
    let step = step_of(state, key);
    state.classifier.embeddings().with(|m| {
        m.get(&key)
            .map_or((0, 0), |e| (e.len() / len, fingerprint(e, len, step)))
    })
}

/// The step between window starts the run for `key` asked for. Reactive.
fn step_of(state: AppState, key: RunKey) -> f64 {
    state
        .classifier
        .results()
        .with(|m| m.get(&key).map_or(0.0, |r| r.step_secs))
}

/// The current state of the sound groups of one run.
pub struct Current {
    /// The grouping with the picked number of groups; `None` with too few
    /// windows that are not quiet.
    pub grouping: Option<Rc<Grouping>>,
    /// Per window, whether it is quiet and has no group.
    pub quiet: Rc<Vec<bool>>,
    /// Windows that are not quiet (the ones grouped).
    pub kept: usize,
}

/// The current grouping of `file`'s windows for `method` and the channels now
/// chosen, with the picked number of groups, and which windows are quiet.
/// `None` until worked out or when the row is off. Reactive. While a run adds
/// windows, the last grouping is returned until the next one is ready; windows
/// after it have no group.
pub fn current(state: AppState, file: u64, method: Method) -> Option<Current> {
    UPDATED.with(|t| t.track());
    if !state.call_detection.sound_groups().get() {
        return None;
    }
    let k = state.call_detection.sound_group_count().get();
    let key = run_key(state, file, method);
    let (windows, first) = embedded(state, key);
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let e = c.get_mut(&key)?;
        // Made from other embeddings (a new run that is shorter so far).
        if e.first != first || e.windows > windows {
            return None;
        }
        Some(Current {
            grouping: group_now(e, k),
            quiet: e.quiet.clone(),
            kept: e.reduced.n,
        })
    })
}

/// `e`'s grouping into `k` groups, worked out now if it is not cached
/// (k-means on the reduced windows: a few ms), so a new number of groups
/// shows at once.
fn group_now(e: &mut Entry, k: usize) -> Option<Rc<Grouping>> {
    e.groupings
        .entry(k)
        .or_insert_with(|| sg::group(&e.reduced, k).map(Rc::new))
        .clone()
}

/// A class's name as shown, from the run's labels.
fn class_name(run: &ClassifierRun, class: u16) -> String {
    run.labels
        .get(class as usize)
        .map_or_else(|| "Unknown".to_string(), display_name)
}

fn hints(run: &ClassifierRun, tops: &[GroupTop]) -> Vec<String> {
    sg::hints(tops, |c| class_name(run, c))
}

/// The "Sound groups" row for `run`, each group's hover name ("Group 2:
/// mostly Gentoo Penguin"), and per window whether it is quiet (empty cell,
/// no group). Reactive. `None` when there is no grouping.
pub fn row(
    state: AppState,
    file: u64,
    method: Method,
    run: &ClassifierRun,
) -> Option<(ScoreRow, Vec<String>, Vec<bool>)> {
    let Current {
        grouping, quiet, ..
    } = current(state, file, method)?;
    let g = grouping?;
    let names = hints(run, &sg::group_tops(&g, run))
        .iter()
        .enumerate()
        .map(|(i, hint)| format!("Cluster {}: {hint}", i + 1))
        .collect();
    // The grouping and the quiet flags are in the embeddings' order, the
    // order the windows arrived; the row is in time order.
    let cells = run
        .windows
        .iter()
        .map(|w| {
            g.of_window
                .get(w.slot as usize)
                .copied()
                .flatten()
                .map(f32::from)
        })
        .collect();
    let quiet = run
        .windows
        .iter()
        .map(|w| quiet.get(w.slot as usize).copied().unwrap_or(false))
        .collect();
    Some((
        ScoreRow {
            kind: ScoreRowKind::Groups,
            label: "Sound clusters".to_string(),
            scientific: String::new(),
            unlikely: false,
            colour: None,
            cells,
        },
        names,
        quiet,
    ))
}

/// The band the quiet check measures in, in Hz: the part of the spectrum
/// the model looks at, less rumble under 250 Hz. BirdNET looks at 0 to
/// 15 kHz of its 48 kHz input, and BirdNET+ V3.0's mel bands also stop near
/// 15 kHz; BattyBirdNET is BirdNET on audio slowed from
/// 256 kHz, so its band is 256 / 48 times higher.
fn band(method: Method) -> (f32, f32) {
    crate::classifier::quiet::model_band(method)
}

/// Samples read per piece when measuring levels.
const LEVEL_PIECE: u64 = 1 << 20;

/// What [`measure`] found.
enum Measured {
    Levels(Option<Rc<FrameLevels>>),
    /// The file was left, or other channels chosen, before the measuring
    /// finished.
    Abandoned,
}

/// The frame levels for `key`, from the cache or by reading the
/// whole file in pieces with the page drawing in between. A piece that
/// cannot be read counts as silence, as it does in the run.
async fn measure(state: AppState, key: RunKey) -> Measured {
    let (channels, method) = key;
    let found = state.library.files().with_untracked(|files| {
        files
            .iter()
            .find(|f| f.id == channels.file)
            .map(|f| (f.audio.source.clone(), f.audio.sample_rate))
    });
    let Some((source, rate)) = found else {
        return Measured::Levels(None);
    };
    let total = source.total_samples();
    let cached = LEVELS.with(|l| {
        l.borrow()
            .get(&key)
            .filter(|l| l.total_samples == total)
            .map(|l| l.levels.clone())
    });
    if let Some(levels) = cached {
        return Measured::Levels(levels);
    }
    let mut meter = LevelMeter::new(
        rate,
        method.window_secs() / FRAMES_PER_WINDOW as f64,
        band(method),
    );
    let mut at = 0u64;
    while at < total {
        let len = LEVEL_PIECE.min(total - at) as usize;
        let read = crate::audio::streaming_source::read_region_ready(
            &*source,
            channels.view,
            at,
            len,
        )
        .await;
        if !crate::channel_choice::is_current(state, channels) {
            return Measured::Abandoned;
        }
        let samples = read.unwrap_or_else(|| vec![0.0; len]);
        meter.push(&samples);
        if samples.len() < len {
            if source.length_is_estimated() {
                break;
            }
            meter.push(&vec![0.0; len - samples.len()]);
        }
        at += len as u64;
        crate::web_util::yield_now().await;
    }
    let levels = Some(Rc::new(meter.finish()));
    LEVELS.with(|l| {
        l.borrow_mut().insert(
            key,
            Levels {
                total_samples: total,
                levels: levels.clone(),
            },
        )
    });
    Measured::Levels(levels)
}

/// The cached levels for `key`, if measured: `Some(None)` when the file
/// could not be found.
fn cached_levels(key: RunKey) -> Option<Option<Rc<FrameLevels>>> {
    LEVELS.with(|l| l.borrow().get(&key).map(|l| l.levels.clone()))
}

/// Work out the quiet windows, the reduction for `key` and its grouping into
/// `k` groups, one round at a time with the page drawing in between. With
/// `measure_levels`, the file's levels are measured if not cached; without,
/// cached levels are used if there are any. The cache entry is replaced only
/// once all is ready, so the row keeps showing the last grouping until then.
fn compute(state: AppState, key: RunKey, k: usize, measure_levels: bool, done: ArcTrigger) {
    BUSY.with(|b| b.set(true));
    spawn_local(async move {
        crate::web_util::yield_now().await;
        let levels = if measure_levels {
            match measure(state, key).await {
                Measured::Levels(l) => Some(l),
                Measured::Abandoned => {
                    BUSY.with(|b| b.set(false));
                    done.notify();
                    return;
                }
            }
        } else {
            cached_levels(key)
        };
        let quiet_checked = levels.is_some();
        // Each window's own start and end (overlapping windows each get
        // their whole window checked), in the embeddings' order.
        let times: Vec<(f64, f64)> = state.classifier.results().with_untracked(|m| {
            m.get(&key).map_or_else(Vec::new, |r| {
                let mut t = vec![(0.0, 0.0); r.windows.len()];
                for w in &r.windows {
                    if let Some(slot) = t.get_mut(w.slot as usize) {
                        *slot = (w.start_s, w.end_s);
                    }
                }
                t
            })
        });
        let len = key.1.embedding_len();
        let step = untrack(|| step_of(state, key));
        let started = state.classifier.embeddings().with_untracked(|m| {
            m.get(&key).map(|e| {
                let w = e.len() / len;
                let mut quiet = match levels.as_ref().and_then(Option::as_ref) {
                    Some(l) => quiet::quiet_windows(l, &times[..w.min(times.len())]),
                    None => Vec::new(),
                };
                quiet.resize(w, false);
                let reducer = sg::Reducer::new(&e[..w * len], len, &quiet);
                (w, fingerprint(e, len, step), quiet, reducer)
            })
        });
        if let Some((windows, first, quiet, mut reducer)) = started {
            // About 20 ms a round for an hour of BirdNET, natively.
            let mut took_ms = 0.0;
            loop {
                let t0 = now_ms();
                let finished = reducer.step();
                took_ms += now_ms() - t0;
                if finished {
                    break;
                }
                crate::web_util::yield_now().await;
            }
            let mut entry = Entry {
                windows,
                first,
                quiet: Rc::new(quiet),
                quiet_checked,
                reduced: Rc::new(reducer.finish()),
                groupings: HashMap::new(),
                took_ms,
                done_at: now_ms(),
            };
            group_now(&mut entry, k);
            CACHE.with(|c| c.borrow_mut().insert(key, entry));
        }
        BUSY.with(|b| b.set(false));
        UPDATED.with(|t| t.notify());
        done.notify();
    });
}

/// Keep the grouping of the current file up to date while the row is on.
/// Call once, from the component that draws the rows.
pub fn drive(state: AppState) {
    let tick = ArcTrigger::new();
    Effect::new(move |_| {
        tick.track();
        if !state.call_detection.sound_groups().get() {
            return;
        }
        let k = state.call_detection.sound_group_count().get();
        let Some(method) = state.call_detection.method().get().classifier() else {
            return;
        };
        let Some(file) = state.current_file_id_tracked() else {
            return;
        };
        let key = run_key(state, file, method);
        let (windows, first) = embedded(state, key);
        if windows == 0 || BUSY.with(Cell::get) || WAITING.with(|w| w.get() == Some(key)) {
            return;
        }
        // An Analyse going, or the live view adding readings while the file
        // plays (`classifier::played`): both add windows often, so the
        // grouping is redone at most every `RUN_GAP_MS`, and the levels are
        // measured once they stop.
        let running = state.classifier.run().with(|r| match r {
            RunStatus::Running {
                file_id, method: m, ..
            }
            | RunStatus::LoadingModel { file_id, method: m } => *file_id == file && *m == method,
            _ => false,
        }) || state.classifier.live_filling().get() == Some(key);
        // Too few windows for `k` groups even with none quiet (a paused
        // reading or two from the live view): the file's levels are not
        // measured for them.
        let too_few = windows <= k;
        let cached = CACHE.with(|c| {
            c.borrow().get(&key).map(|e| {
                (
                    // Made from these windows, and with the quiet check
                    // once the run has stopped.
                    e.windows == windows
                        && e.first == first
                        && (running || too_few || e.quiet_checked),
                    e.done_at + RUN_GAP_MS.max(10.0 * e.took_ms),
                )
            })
        });
        match cached {
            // Up to date. A missing number of groups is worked out by
            // `current` when the row asks for it.
            Some((true, _)) => {}
            Some((false, due)) if running && due > now_ms() => {
                WAITING.with(|w| w.set(Some(key)));
                let tick = tick.clone();
                let wait = (due - now_ms()).ceil() as i32;
                spawn_local(async move {
                    crate::web_util::sleep_ms(wait).await;
                    WAITING.with(|w| {
                        if w.get() == Some(key) {
                            w.set(None);
                        }
                    });
                    tick.notify();
                });
            }
            _ => compute(state, key, k, !running && !too_few, tick.clone()),
        }
    });
}

/// `1 window`, `41 windows`.
fn windows_text(n: usize) -> String {
    if n == 1 {
        "1 window".to_string()
    } else {
        format!("{n} windows")
    }
}

/// "9 quiet windows are not grouped".
fn quiet_text(n: usize) -> String {
    if n == 1 {
        "1 quiet window is not clustered".to_string()
    } else {
        format!("{n} quiet windows are not clustered")
    }
}

/// The legend under the controls: one line per group, or why there is none,
/// and how many quiet windows were left out.
fn legend(state: AppState, file: u64, method: Method) -> Option<AnyView> {
    let k = state.call_detection.sound_group_count().get();
    let cur = current(state, file, method);
    let quiet = cur
        .as_ref()
        .map_or(0, |c| c.quiet.iter().filter(|&&q| q).count());
    state.classifier.results().with(|m| {
        let key = run_key(state, file, method);
        let run = m.get(&key)?;
        // Overlapping windows would count the same audio more than once, so
        // the legend gives times: the length of the windows' cells.
        let overlapping = run.overlapping();
        let quiet_note = (quiet > 0).then(|| {
            let text = if overlapping {
                let flags = cur.as_ref().map(|c| c.quiet.clone()).unwrap_or_default();
                let secs: f64 = run
                    .windows
                    .iter()
                    .zip(run.cells())
                    .filter(|(w, _)| flags.get(w.slot as usize) == Some(&true))
                    .map(|(_, (s, e))| e - s)
                    .sum();
                format!("{} of quiet audio is not clustered", time_amount(secs))
            } else {
                quiet_text(quiet)
            };
            view! { <div class="detection-status-note sound-groups-note">{text}</div> }
        });
        let Some(g) = cur.as_ref().and_then(|c| c.grouping.clone()) else {
            // A run that will never have enough windows says so; one still
            // going may get them.
            let (windows, _) = embedded(state, key);
            let kept = cur.as_ref().map_or(windows, |c| c.kept);
            let short = run.complete && windows > 0 && kept < k + 1;
            let text = if quiet > 0 {
                format!(
                    "{k} clusters need at least {} windows with sound. This file has {kept}.",
                    k + 1
                )
            } else {
                format!(
                    "{k} clusters need at least {} windows. This file has {}.",
                    k + 1,
                    windows_text(windows)
                )
            };
            return short.then(|| {
                view! {
                    <div class="detection-status-note sound-groups-note">{text}</div>
                    {quiet_note}
                }
                .into_any()
            });
        };
        let tops = sg::group_tops(&g, run);
        let rows = tops
            .iter()
            .zip(hints(run, &tops))
            .enumerate()
            .map(|(i, (top, hint))| {
                let detail = top.top.map(|(class, count)| {
                    let second = top.second.map_or_else(String::new, |c| {
                        format!("\nMost often second: {}", class_name(run, c))
                    });
                    let share = if overlapping {
                        format!("{} of {}", time_amount(top.top_secs), time_amount(top.secs))
                    } else {
                        format!("{count} of {} windows", top.size)
                    };
                    format!(
                        "Top class in {share}: {}\nAverage confidence: {:.2}{second}",
                        class_name(run, class),
                        top.mean
                    )
                });
                let size = if overlapping {
                    time_amount(top.secs)
                } else {
                    windows_text(top.size)
                };
                view! {
                    <tr title=detail>
                        <td class="detection-col-kind">
                            <span
                                class="map-key sound-groups-swatch"
                                style:background=GROUP_COLOURS[i.min(GROUP_COLOURS.len() - 1)]
                            ></span>
                            {format!("Cluster {}", i + 1)}
                            <div class="sound-groups-hint">{hint}</div>
                        </td>
                        <td class="detection-col-num">{size}</td>
                    </tr>
                }
            })
            .collect::<Vec<_>>();
        let shared_note = sg::shared_class(&tops).map(|class| {
            let text = sg::shared_note(tops.len(), &class_name(run, class));
            view! { <div class="detection-status-note sound-groups-note">{text}</div> }
        });
        Some(
            view! {
                <table class="detection-table sound-groups-legend">
                    <tbody>{rows}</tbody>
                </table>
                {shared_note}
                {quiet_note}
            }
            .into_any(),
        )
    })
}

/// What the "Sound clusters" row is, for its tooltip.
pub const CLUSTERS_HELP: &str =
    "Windows clustered by how alike they sound (k-means on the model's embeddings)";

/// The "Sound clusters" row of the Call detection tab's list: a swatch in
/// the clusters' colours, the name, the 2 / 3 / 4 choice while the row is
/// shown above the spectrogram, and the pin (`pin`, from the panel). While
/// pinned, the legend (one line per cluster) and its notes sit under it.
/// `cols` is the number of columns before the pin column.
pub fn list_rows(
    state: AppState,
    method: Method,
    current_file: Memo<Option<u64>>,
    save: fn(AppState),
    cols: usize,
    pin: AnyView,
) -> impl IntoView {
    let on = move || state.call_detection.sound_groups().get();
    let count_buttons = move || {
        on().then(|| {
            let buttons = GROUP_CHOICES
                .iter()
                .map(|&n| {
                    let picked = move || state.call_detection.sound_group_count().get() == n;
                    view! {
                        <button
                            class=move || if picked() { "psd-btn psd-btn-active" } else { "psd-btn" }
                            aria-pressed=move || picked().to_string()
                            aria-label=format!("{n} clusters")
                            title=format!("{n} clusters")
                            on:click=move |ev: web_sys::MouseEvent| {
                                ev.stop_propagation();
                                state.call_detection.sound_group_count().set(n);
                                save(state);
                            }
                        >{n.to_string()}</button>
                    }
                })
                .collect::<Vec<_>>();
            view! { <span class="psd-btn-group cd-cluster-count" role="group" aria-label="Number of clusters">{buttons}</span> }
        })
    };
    // The swatch: the clusters' colours side by side.
    let stops = GROUP_COLOURS
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let (a, b) = (i * 25, (i + 1) * 25);
            format!("{c} {a}% {b}%")
        })
        .collect::<Vec<_>>()
        .join(", ");
    view! {
        <tr class="cd-row-clusters" title=CLUSTERS_HELP>
            <td class="detection-col-kind" colspan=cols.to_string()>
                <span class="cd-name-line">
                    <span
                        class="map-key sound-groups-swatch"
                        style=format!("background:linear-gradient(90deg, {stops})")
                    ></span>
                    <span>"Sound clusters"</span>
                    {count_buttons}
                </span>
            </td>
            <td class="cd-col-pin">{pin}</td>
        </tr>
        {move || {
            if !on() {
                return None;
            }
            let legend = legend(state, current_file.get()?, method)?;
            Some(view! {
                <tr class="cd-sub">
                    <td colspan=(cols + 1).to_string()>{legend}</td>
                </tr>
            })
        }}
    }
}
