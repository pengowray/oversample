//! The BirdNET, BattyBirdNET, Perch and BirdNET+ V3.0 part of the Call
//! detection tab: download the model, analyse the current file, list the
//! species found, and add them as annotations. The calls it makes are in
//! `crate::classifier`.
//!
//! Order on screen (the layout the owner approved on 2026-11-21):
//!
//! 1. The action (download, Analyse, progress) with the settings button
//!    beside it, a line listing the settings in force, and the settings
//!    themselves when opened (Step, minimum confidence, place and "Mark birds
//!    unlikely here", boxes on the spectrogram; `settings.rs`).
//! 2. "At the play position" (`live_view.rs`), for the methods with live
//!    readings.
//! 3. "In this recording" (`in_recording.rs`): one list of the species
//!    found, the sound clusters and the picked components, each with a pin
//!    that shows it in a row above the spectrogram; then the search that
//!    adds a row (`species_search.rs`).
//! 4. Folds: "Every window" (`every_window.rs`) and "Add N annotations"
//!    (`annotate.rs`).
//! 5. One line about the stored model, and the attribution the model's
//!    licence asks for (`model_line.rs`).
//!
//! The cells and pins the lists share are in `rows.rs`.

use super::annotate::annotate_body;
use super::bird_boxes;
use super::coverage::{self, Coverage};
use super::event_target_value;
use super::every_window::window_table;
use super::in_recording::in_recording_section;
use super::listed::{keep_note, listed, Listed};
use super::live_view::LiveView;
use super::model_line::model_line;
use super::parts::{action_block, download_progress, longer, no_recording, Busy, Fold};
use super::settings::{place_fact, place_rows, step_row};
use super::species_map::SpeciesMapDialog;
use crate::channel_choice::measured_untracked;
use crate::classifier::parts::{self, Length};
use crate::classifier::summary;
use crate::classifier::{
    self, catalog, location, ClassifierError, DownloadStatus, Method, MethodFacts, ModelChoice,
    RunStatus,
};
use crate::components::off_button::OffButton;
use crate::off::{self, Off};
use crate::progress_text::{as_wide_as, percent};
use crate::state::store_fields::*;
use crate::state::{AppState, ClassifierStateStoreFields};
use leptos::prelude::*;
use leptos::task::spawn_local;

const MB: f64 = 1_000_000.0;

/// `67 MB`, or `0.1 MB` for a small file.
pub(crate) fn mb(bytes: u64) -> String {
    let m = bytes as f64 / MB;
    if m >= 10.0 {
        format!("{m:.0}\u{a0}MB")
    } else {
        format!("{:.1}\u{a0}MB", m.max(0.1))
    }
}

/// `Downloading model: 5 of 72 MB`. `what` is "model" or "models".
pub(super) fn downloading_text(what: &str, share: f64, bytes: u64) -> String {
    let whole_mb = |bytes: f64| format!("{:.0}", bytes / MB);
    let done = as_wide_as(&whole_mb(share * bytes as f64), &whole_mb(bytes as f64));
    format!("Downloading {what}: {done} of {}", mb(bytes))
}

/// `1,200`
fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Windows a run of a `duration`-second recording gives. The worker drops a
/// last window holding less than a third of a window of audio, unless it is
/// the only one (`birdnet-worker/src/windows.rs`).
fn expected_windows(duration: f64, window: f64) -> usize {
    let full = (duration / window).floor() as usize;
    let tail = duration - full as f64 * window;
    full + usize::from(full == 0 || tail >= window / 3.0)
}

/// `3 s`, `0.56 s`
fn window_len(secs: f64) -> String {
    if secs >= 1.0 {
        format!("{secs:.0} s")
    } else {
        format!("{secs:.2} s")
    }
}

/// What the panel needs to know about this file's results for its method.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct RunInfo {
    pub(super) windows: usize,
    /// Windows Analyse made; the rest are readings at the play position.
    pub(super) analysed: usize,
    /// Of those, the windows end to end (`ClassifierRun::end_to_end_windows`).
    pub(super) end_to_end: usize,
    pub(super) complete: bool,
    pub(super) whole_file: bool,
    pub(super) region: Option<classifier::BatScope>,
    pub(super) window_secs: f64,
    /// The step the Analyse asked for, and the step the whole recording has
    /// so far (`ClassifierRun::step_secs`, `spacing_secs`).
    pub(super) step_secs: f64,
    pub(super) spacing_secs: f64,
}

/// The longest recording Analyse starts on by itself, in seconds.
pub(super) const AUTO_ANALYSE_MAX_SECS: f64 = 600.0;

thread_local! {
    /// The files, channels and methods Analyse has started on by itself this
    /// session: a run the user stopped, or that failed, is not started again.
    static AUTO_ANALYSED: std::cell::RefCell<std::collections::HashSet<classifier::RunKey>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
}

/// The sound of file `file` has changed: Analyse can start on it again by itself.
pub(super) fn sound_changed(file: u64) {
    AUTO_ANALYSED.with(|a| a.borrow_mut().retain(|(channels, _)| channels.file != file));
}

/// True when Analyse is about to start by itself on the file, channels and
/// method of `key`, whose tab is shown: it waits for the list of downloaded
/// models, or for another run to end.
pub(super) fn starts_soon(state: AppState, key: classifier::RunKey) -> bool {
    let (channels, method) = key;
    let choice = match method {
        Method::BirdNet => ModelChoice::BirdNet,
        Method::Perch => ModelChoice::Perch,
        Method::BirdNetV3 => ModelChoice::BirdNetV3,
        Method::Bats => return false,
    };
    if AUTO_ANALYSED.with(|a| a.borrow().contains(&key)) || untrack(|| off::sound_is_partial(state))
    {
        return false;
    }
    let short = state.library.files().with_untracked(|files| {
        files
            .iter()
            .any(|f| f.id == channels.file && f.audio.duration_secs <= AUTO_ANALYSE_MAX_SECS)
    });
    let analysed = state
        .classifier
        .results()
        .with_untracked(|m| m.get(&key).is_some_and(|r| r.analysed_windows() > 0));
    let files = classifier::run_files(state, channels.file, choice);
    let here = state.classifier.downloads().with_untracked(|m| {
        files.iter().all(|f| {
            matches!(
                m.get(f.id),
                None | Some(DownloadStatus::Unknown | DownloadStatus::Downloaded)
            )
        })
    });
    short && !analysed && here
}

/// Download what `choice` still needs (a region's classifier is about 0.1 MB,
/// all 11 are 1.1 MB),
/// then analyse the current file, or only `part` of it (from and to, in
/// seconds), with `step_secs` between window starts. Nothing is analysed after
/// a Stop during the download, or when other channels are chosen or another
/// analysis is started.
fn analyse(
    state: AppState,
    file_id: u64,
    choice: ModelChoice,
    step_secs: f64,
    part: Option<(f64, f64)>,
) {
    let run = move || match part {
        None => classifier::run(state, file_id, choice, step_secs),
        Some((from, to)) => {
            let channels = measured_untracked(state, file_id);
            classifier::analyse_range(state, channels, choice, from, to, step_secs);
        }
    };
    state.call_detection.selected_window().set(None);
    state.call_detection.picked_box().set(None);
    // With bird boxes on, BirdBox's model too.
    let files = classifier::run_files(state, file_id, choice);
    if untrack(|| classifier::files_ready(state, &files)) {
        run();
        return;
    }
    let method = choice.method();
    let channels = measured_untracked(state, file_id);
    classifier::show_start(state, channels, method, part);
    // Stop and a new analysis raise it.
    let generation = state.classifier.generation().get_untracked();
    spawn_local(async move {
        let downloaded = classifier::ensure_files(state, files).await;
        if state.classifier.generation().get_untracked() != generation
            || measured_untracked(state, file_id) != channels
        {
            return;
        }
        match downloaded {
            Ok(()) => run(),
            Err(error) => state.classifier.run().set(RunStatus::Failed {
                file_id,
                method,
                error,
            }),
        }
    });
}

/// The large files the panel's download button and Delete stand for:
/// BirdNET's backbone (shared by BirdNET and BattyBirdNET; labels and regional
/// classifiers are small and download on Analyse), all of Perch's files, or
/// BirdNET+ V3.0's one file.
pub(super) fn model_files(method: Method) -> Vec<&'static catalog::ModelFile> {
    match method {
        Method::BirdNet | Method::Bats => vec![&catalog::BACKBONE],
        Method::Perch => catalog::PERCH_FILES.to_vec(),
        Method::BirdNetV3 => vec![&catalog::BIRDNET_V3],
    }
}

/// One status for several files: failed or unknown if any is, downloading
/// (with the share of all their bytes) while any is, downloaded when all are.
pub(super) fn combined_status(
    downloads: &std::collections::HashMap<&'static str, DownloadStatus>,
    files: &[&'static catalog::ModelFile],
) -> DownloadStatus {
    let total: u64 = files.iter().map(|f| f.size).sum();
    let mut done = 0.0;
    let mut downloading = false;
    let mut missing = false;
    for f in files {
        match downloads.get(f.id).cloned().unwrap_or_default() {
            DownloadStatus::Failed(e) => return DownloadStatus::Failed(e),
            DownloadStatus::Unknown => return DownloadStatus::Unknown,
            DownloadStatus::Downloaded => done += f.size as f64,
            DownloadStatus::Downloading { fraction } => {
                downloading = true;
                done += fraction * f.size as f64;
            }
            DownloadStatus::NotDownloaded => missing = true,
        }
    }
    if downloading {
        DownloadStatus::Downloading {
            fraction: done / total.max(1) as f64,
        }
    } else if missing {
        DownloadStatus::NotDownloaded
    } else {
        DownloadStatus::Downloaded
    }
}

#[component]
pub(super) fn ClassifierSection(method: Method) -> impl IntoView {
    let state = expect_context::<AppState>();
    let bats = method == Method::Bats;
    // The BattyBirdNET region in use: the one picked, or Auto's for this file.
    let bat_scope = Memo::new(move |_| classifier::bat_pick::bat_scope(state));
    let choice = move || match method {
        Method::BirdNet => ModelChoice::BirdNet,
        Method::Bats => ModelChoice::Bats(bat_scope.get()),
        Method::Perch => ModelChoice::Perch,
        Method::BirdNetV3 => ModelChoice::BirdNetV3,
    };

    // Which model files are on this device; checked once per opening.
    classifier::refresh_downloads(state);

    // Merging neighbouring windows suits bats: one pass is many 0.56 s
    // windows. Shared with the Keep button of the Call detection results
    // overlay row.
    let merge = RwSignal::from(crate::kept::options::merge(method));
    let show_credits = RwSignal::new(false);
    let map_open = RwSignal::new(false);
    let settings_open = RwSignal::new(false);

    let current_file = Memo::new(move |_| state.current_file_id_tracked());
    let source_rate = Memo::new(move |_| {
        let idx = state.library.current_index().get();
        state.library.files().with(|files| {
            idx.and_then(|i| files.get(i))
                .map(|f| (f.audio.sample_rate, f.audio.duration_secs))
        })
    });
    let model_size: u64 = model_files(method).iter().map(|f| f.size).sum();
    let backbone = Memo::new(move |_| {
        state
            .classifier
            .downloads()
            .with(|m| combined_status(m, &model_files(method)))
    });
    // The large files the action stands for: the model's, and with bird
    // boxes on (BirdNET+ V3.0) BirdBox's model too.
    let action_files = move || {
        let mut files = model_files(method);
        let boxes = method == Method::BirdNetV3
            && state.call_detection.bird_boxes().get()
            && current_file
                .get()
                .is_some_and(|f| classifier::finds_boxes(state, f, ModelChoice::BirdNetV3));
        if boxes {
            files.push(&catalog::JUST_BIRD);
        }
        files
    };
    let action_status = Memo::new(move |_| {
        let files = action_files();
        state
            .classifier
            .downloads()
            .with(|m| combined_status(m, &files))
    });
    // This file's results for this method, from the channels now chosen.
    let results_info = Memo::new(move |_| {
        let key = classifier::run_key(state, current_file.get()?, method);
        state.classifier.results().with(|m| {
            m.get(&key).map(|r| RunInfo {
                windows: r.windows.len(),
                analysed: r.analysed_windows(),
                end_to_end: r.end_to_end_windows(),
                complete: r.complete,
                whole_file: r.whole_file,
                region: r.region,
                window_secs: r.window_secs,
                step_secs: r.step_secs,
                spacing_secs: r.spacing_secs,
            })
        })
    });
    // An Analyse has run on this file (readings at the play position also
    // go into the results, so having results is not enough).
    let analysed = Memo::new(move |_| results_info.get().is_some_and(|r| r.analysed > 0));
    // The Step picked for the next Analyse (saved for every classifier).
    let step_pick = RwSignal::new(crate::settings::get_classifier_step());
    let min_conf = move || classifier::min_confidence(state, method);
    let part = listed();
    let summary = Memo::new(move |_| {
        let part = part.get();
        let key = classifier::run_key(state, current_file.get()?, method);
        let min = min_conf();
        state.classifier.results().with(|m| {
            m.get(&key)
                .map(|r| summary::summarise_where(r, min, |cell| part.cut(cell)))
        })
    });
    // Not for each step of a part that moves: the buttons are made again.
    let part_chosen = Memo::new(move |_| matches!(part.get(), Listed::Part(..)));
    // "Analyse this part" has nothing left to score.
    let part_scored = Memo::new(move |_| {
        let (Listed::Part(from, to), Some(file)) = (part.get(), current_file.get()) else {
            return false;
        };
        let (channels, _) = classifier::run_key(state, file, method);
        let step = step_pick.get().secs(method);
        classifier::range_is_scored(state, channels, method, (from, to), step)
    });
    let run_status = move || state.classifier.run().get();
    let busy_here = move || {
        let file = current_file.get();
        match run_status() {
            RunStatus::LoadingModel { file_id, method: m }
            | RunStatus::Running {
                file_id, method: m, ..
            } => Some(file_id) == file && m == method,
            RunStatus::Rescoring { file_id, .. } => Some(file_id) == file && bats,
            _ => false,
        }
    };

    // A new region relabels this file's bat results from the stored
    // embeddings; the backbone does not run again.
    if bats {
        Effect::new(move |_| {
            let region = bat_scope.get();
            let Some(file) = current_file.get() else {
                return;
            };
            let Some(RunInfo {
                windows: n,
                region: Some(have),
                ..
            }) = results_info.get()
            else {
                return;
            };
            if n > 0 && have != region && !state.classifier.run().with_untracked(|r| r.is_busy()) {
                state.call_detection.selected_window().set(None);
                if let Err(error) = classifier::rescore(state, file, region) {
                    state.classifier.run().set(RunStatus::Failed {
                        file_id: file,
                        method,
                        error,
                    });
                }
            }
        });
    }

    // Analyse runs by itself, once for each file, channels read and method,
    // when the model is on this device and they have no Analyse yet: results
    // then cover the whole recording without Play being pressed. Long
    // recordings are left to the button, since the run takes a while and can
    // heat a phone.
    Effect::new(move |_| {
        let Some(file) = current_file.get() else {
            return;
        };
        let Some((rate, secs)) = source_rate.get() else {
            return;
        };
        if action_status.get() != DownloadStatus::Downloaded
            || analysed.get()
            || off::sound_is_partial(state)
            || state.classifier.run().with(|r| r.is_busy())
            || secs > AUTO_ANALYSE_MAX_SECS
            || method.min_source_rate().is_some_and(|min| rate < min)
        {
            return;
        }
        let choice = choice();
        let key = classifier::run_key(state, file, method);
        if !AUTO_ANALYSED.with(|a| a.borrow_mut().insert(key)) {
            return;
        }
        let step = step_pick.get_untracked().secs(method);
        analyse(state, file, choice, step, None);
    });

    // ── 1. The action ────────────────────────────────────────────────────
    // "Analysing 3 s windows: 12 of 40", from how many are done.
    let counted = move |done: Option<usize>| {
        // Windows end to end: Analyse's own, without the readings at the
        // play position kept in the results and the windows round the bird
        // boxes between them.
        let (windows, window_secs) = results_info
            .get()
            .map(|r| (r.end_to_end, r.window_secs))
            .unwrap_or((0, method.window_secs()));
        let total = source_rate
            .get()
            .map(|(_, dur)| expected_windows(dur, window_secs))
            .unwrap_or(0)
            .max(windows);
        let n = as_wide_as(&thousands(done.unwrap_or(total)), &thousands(total));
        let total = thousands(total);
        let len = window_len(window_secs);
        format!("Analysing {len} windows: {n} of {total}")
    };
    const FINDING_BOXES: &str = "Finding bird sound boxes: ";
    let longest = Memo::new(move |_| match current_file.get() {
        Some(_) => longer(counted(None), format!("{FINDING_BOXES}{}", percent(1.0))),
        None => String::new(),
    });
    let progress = Memo::new(move |_| {
        let file_id = current_file.get()?;
        if !busy_here() {
            // A run another method started on this file (Birds and bats finds
            // sounds when the tab opens).
            return super::combined::run_on(state, file_id)
                .then(|| super::combined::other_run_progress(state));
        }
        let (text, done) = match run_status() {
            RunStatus::LoadingModel { .. } => (
                bird_boxes::download_text(state)
                    .unwrap_or_else(|| "Loading the model\u{2026}".to_string()),
                None,
            ),
            RunStatus::Rescoring { scope, .. } => {
                (format!("Relabelling for {}\u{2026}", scope.label()), None)
            }
            // Just-Bird finding the bird boxes, before they are named.
            RunStatus::Running {
                fraction,
                finding_boxes: true,
                ..
            } => (
                format!("{FINDING_BOXES}{}", percent(fraction)),
                Some(fraction),
            ),
            // The passes that score the windows that name the bird boxes.
            RunStatus::Running {
                fraction,
                naming_boxes: true,
                ..
            } => (
                format!("Naming bird sound boxes: {}", percent(fraction)),
                Some(fraction),
            ),
            // A later pass of a run with a shorter step: the step it brings
            // the whole recording to.
            RunStatus::Running {
                fraction,
                refining: Some(step),
                ..
            } => (
                format!(
                    "Refining to a {} step: {}",
                    summary::step_text(step),
                    percent(fraction)
                ),
                Some(fraction),
            ),
            RunStatus::Running {
                fraction,
                of_part: true,
                ..
            } => (
                format!("Analysing this part: {}", percent(fraction)),
                Some(fraction),
            ),
            RunStatus::Running { fraction, .. } => {
                let done = results_info.get().map_or(0, |r| r.end_to_end);
                (counted(Some(done)), Some(fraction))
            }
            _ => (String::new(), None),
        };
        Some(Busy {
            longest: longer(longest.get(), text.clone()),
            text,
            done,
        })
    });
    // An Analyse of the whole recording by this method. The button for a part
    // goes when it is pressed, not when it ends.
    let runs_whole = Memo::new(move |_| {
        run_status().analysing() == current_file.get().map(|f| (f, method))
            && state.classifier.run_part().get().is_none()
    });
    // Download or Analyse.
    let primary = move || {
        let Some(file_id) = current_file.get() else {
            return no_recording(state).into_any();
        };
        // What a download fetches: the files the run needs that are not on
        // this device (with bird boxes on, BirdBox's model too).
        state.call_detection.bird_boxes().track();
        let missing = move || {
            let files = classifier::run_files(state, file_id, choice());
            state.classifier.downloads().with_untracked(|m| {
                files
                    .into_iter()
                    .filter(|f| m.get(f.id) != Some(&DownloadStatus::Downloaded))
                    .collect::<Vec<_>>()
            })
        };
        let total_size: u64 = missing().iter().map(|f| f.size).sum();
        let download = move |_| {
            let files = missing();
            spawn_local(async move {
                let _ = classifier::ensure_files(state, files).await;
            });
        };
        let shown_size: u64 = action_files().iter().map(|f| f.size).sum();
        match action_status.get() {
            DownloadStatus::Unknown => {
                return view! { <div class="detection-status"></div> }.into_any();
            }
            DownloadStatus::NotDownloaded => {
                return view! {
                    <button
                        class="sidebar-btn detection-primary-btn"
                        on:click=download
                    >{format!("Download model ({})", mb(total_size))}</button>
                    <div class="detection-status-note">"Runs on this device, not on a server."</div>
                }
                .into_any();
            }
            DownloadStatus::Downloading { fraction } => {
                let text = downloading_text("model", fraction, shown_size);
                return download_progress(text, fraction).into_any();
            }
            DownloadStatus::Failed(e) => {
                return view! {
                    <div class="detection-error">{format!("Download failed. {e}")}</div>
                    <button
                        class="sidebar-btn detection-primary-btn"
                        on:click=download
                    >{format!("Retry download ({})", mb(total_size))}</button>
                }
                .into_any();
            }
            DownloadStatus::Downloaded => {}
        }

        // Bats: the sample rate must reach 96 kHz.
        if let (Some(min), Some((rate, _))) = (method.min_source_rate(), source_rate.get()) {
            if rate < min {
                return view! {
                    <div class="detection-error">{format!(
                        "Sample rate too low: {} kHz. BattyBirdNET needs a sample rate of {} kHz or more.",
                        rate as f64 / 1000.0,
                        min / 1000
                    )}</div>
                }
                .into_any();
            }
        }

        // The method is named in the drop-down above, so the button says
        // only what it does. After a run it is no longer the main action.
        let first = !analysed.get();
        let press = move |part| {
            let step = step_pick.get_untracked().secs(method);
            analyse(state, file_id, choice(), step, part)
        };
        // A recording that is analysed to its end has no part left to do.
        let part_left = part_chosen.get()
            && !results_info.get().is_some_and(|r| r.whole_file)
            && !runs_whole.get();
        view! {
            <div class="cd-analyse">
                <OffButton
                    class=if first || part_left { "sidebar-btn detection-primary-btn" } else { "psd-btn cd-again-btn" }
                    off=Signal::derive(move || off::analyse(state))
                    on_press=Callback::new(move |_| press(None))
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
                                .or_else(|| part_scored.get().then_some(Off::PartAnalysed))
                        })
                        on_press=Callback::new(move |_| {
                            if let Listed::Part(from, to) = part.get_untracked() {
                                press(Some((from, to)));
                            }
                        })
                    >"Analyse this part"</OffButton>
                })}
            </div>
        }
        .into_any()
    };
    // The times that have results from Analyse.
    let times_done = Memo::new(move |_| {
        let file = current_file.get()?;
        let length = Length::of(state, file)?;
        let key = classifier::run_key(state, file, method);
        (state.classifier.results()).with(|m| m.get(&key).map(|r| parts::times_done(r, length)))
    });
    // An Analyse is going whose results are this method's, also as a step of
    // Birds and bats.
    let runs_for = Memo::new(move |_| {
        let stage = state.classifier.combined_stage().get();
        (run_status().analysing())
            .is_some_and(|(f, m)| Some(f) == current_file.get() && (m == method || stage.is_some()))
    });
    // Some of what Analyse was pressed for, in the part listed, has no results.
    let stopped = Memo::new(move |_| {
        let Some(file) = current_file.get() else {
            return false;
        };
        if matches!(run_status(), RunStatus::Failed { file_id, method: m, .. } if file_id == file && m == method)
        {
            return false;
        }
        let Some(length) = Length::of(state, file) else {
            return false;
        };
        let of_part = match part.get() {
            Listed::Part(from, to) => Some(length.span((from, to))),
            _ => None,
        };
        let key = classifier::run_key(state, file, method);
        (state.classifier.results()).with(|m| {
            m.get(&key)
                .is_some_and(|r| parts::part_way(r, length, of_part))
        })
    });
    let has_results = Memo::new(move |_| results_info.get().is_some_and(|r| r.windows > 0));
    // There are results, and none is of the part listed.
    let part_unread = Memo::new(move |_| {
        let (Listed::Part(..), Some(file), true) =
            (part.get(), current_file.get(), has_results.get())
        else {
            return false;
        };
        let key = classifier::run_key(state, file, method);
        !state.classifier.results().with(|m| {
            m.get(&key).is_some_and(|r| {
                r.windows
                    .iter()
                    .any(|w| part.get().takes(w.start_s, w.end_s))
            })
        })
    });
    // The results have the longest windows end to end over all of the recording.
    // While a run scores those round the bird boxes first, before
    // `ClassifierRun::whole_file` says so.
    let end_to_end = Memo::new(move |_| {
        let Some((file, length)) =
            (current_file.get()).and_then(|f| Some((f, Length::of(state, f)?)))
        else {
            return false;
        };
        let key = classifier::run_key(state, file, method);
        (state.classifier.results()).with(|m| {
            (m.get(&key)).is_some_and(|r| {
                r.whole_file || parts::has_windows(r, length, None, method.window_secs(), false)
            })
        })
    });
    // Analyse was pressed for other parts only. The readings at the play
    // position can be of this one.
    let part_not_asked = Memo::new(move |_| {
        let (Listed::Part(..), Some(file)) = (part.get(), current_file.get()) else {
            return false;
        };
        let key = classifier::run_key(state, file, method);
        !state.classifier.results().with(|m| {
            m.get(&key).is_some_and(|r| {
                let mut analysed = r.windows.iter().filter(|w| !w.live);
                analysed.any(|w| part.get().takes(w.start_s, w.end_s))
            })
        })
    });
    // How much of the recording is being analysed, or has results. After a
    // Stop, that some of what is listed has none.
    let coverage_notes = Memo::new(move |_| {
        let length = source_rate.get().map_or(0.0, |(_, d)| d);
        if current_file.get().is_none() {
            return Vec::new();
        }
        if runs_for.get() {
            let part = state.classifier.run_part().get();
            return coverage::analysing(part, length).into_iter().collect();
        }
        let Some(r) = results_info.get().filter(|r| !r.complete && r.windows > 0) else {
            return Vec::new();
        };
        if r.analysed > 0 && end_to_end.get() {
            // Only some of the recording has windows with a shorter step.
            let part_has_step = || match (part.get(), current_file.get()) {
                (Listed::Part(from, to), Some(file)) => {
                    let (channels, _) = classifier::run_key(state, file, method);
                    classifier::range_is_scored(state, channels, method, (from, to), r.step_secs)
                }
                _ => false,
            };
            let note = (r.step_secs < r.spacing_secs && !part_has_step())
                .then(|| summary::step_note(r.spacing_secs, r.step_secs).into());
            return note.into_iter().collect::<Vec<Coverage>>();
        }
        let done = times_done.get().unwrap_or_default();
        let facts = coverage::Facts {
            unread: match r.analysed {
                0 => part_unread.get(),
                _ => part_not_asked.get(),
            },
            stopped: stopped.get(),
            // No Analyse has run on this file (`classifier::played`).
            played: r.analysed == 0,
        };
        coverage::results(&done, length, part.get(), facts)
    });
    let action_notes = move || {
        let file_id = current_file.get()?;
        let error = match run_status() {
            RunStatus::Failed {
                file_id: f,
                method: m,
                error,
            } if f == file_id && m == method => {
                // The action says it when it was the download.
                (!matches!(action_status.get(), DownloadStatus::Failed(_))).then_some(error)
            }
            _ => None,
        };
        let covered = coverage_notes.get();
        (error.is_some() || !covered.is_empty()).then(|| {
            view! {
                <div class="cd-notes">
                    {error.map(|e: ClassifierError| view! { <div class="detection-error">{e.to_string()}</div> })}
                    {covered.into_iter().map(Coverage::view).collect::<Vec<_>>()}
                </div>
            }
        })
    };

    // The settings in force, in one line under the action.
    let facts = move || {
        let mut f = Vec::new();
        if current_file.get().is_none() {
            return f;
        }
        if !summary::step_choices(method).is_empty() {
            f.push(format!(
                "Step {}",
                summary::step_text(step_pick.get().secs(method))
            ));
        }
        f.push(format!("Min confidence {:.2}", min_conf()));
        if let Some(p) = place_fact(state, method, current_file.get()) {
            f.push(p);
        }
        if method == Method::BirdNetV3 {
            f.extend(bird_boxes::facts(state));
        }
        f
    };
    // "Use my location" in the Place row: None idle, Some(None) waiting,
    // Some(Some(msg)) failed.
    let locating: RwSignal<Option<Option<String>>> = RwSignal::new(None);
    let settings = move || {
        settings_open.get().then(|| {
            view! {
                <div class="cd-settings">
                    {step_row(method, step_pick)}
                    <div class="setting-row" title="Matches below this confidence are grey and marked “low” in the lists and above the spectrogram. Annotations are made from the matches at or above it.">
                        <span class="setting-label">"Minimum confidence"</span>
                        <span class="setting-value">{move || format!("{:.2}", min_conf())}</span>
                    </div>
                    <div class="setting-row">
                        <input
                            type="range"
                            class="setting-range"
                            aria-label="Minimum confidence"
                            min="0.05"
                            max="0.95"
                            step="0.05"
                            prop:value=move || min_conf().to_string()
                            on:input=move |ev| {
                                if let Ok(v) = event_target_value(&ev).parse::<f32>() {
                                    classifier::set_min_confidence(state, method, v);
                                }
                            }
                        />
                    </div>
                    {move || place_rows(state, method, current_file, locating, has_results)}
                    {(method == Method::BirdNetV3).then(|| bird_boxes::settings_rows(state, current_file))}
                    <crate::components::overlay_row::OverlayRow
                        overlay=crate::overlays::Overlay::Detections
                        no_settings=true
                        no_keep=true
                    />
                </div>
            }
        })
    };

    // The location list for this file, once it has results and while marking
    // is on (the first time downloads the Geomodel, 16 MB).
    Effect::new(move |_| {
        if !location::applies_to(method) || !state.call_detection.mark_unexpected().get() {
            return;
        }
        // Rerun when "Use my location" gives a place for recordings without one.
        state.classifier.device_position().track();
        if let (Some(file), true) = (current_file.get(), has_results.get()) {
            location::update(state, file);
        }
    });

    // ── 2. At the play position ──────────────────────────────────────────
    let live = method.info().live_model.is_some().then(|| {
        view! { <LiveView method=method current_file=current_file has_results=has_results map_open=map_open /> }
    });

    // ── 3. In this recording ─────────────────────────────────────────────
    let in_recording = move || {
        current_file.get()?;
        Some(in_recording_section(
            state,
            method,
            current_file,
            summary,
            results_info,
            has_results,
            part_unread,
            runs_for,
            bat_scope,
            step_pick,
            part,
        ))
    };

    // ── 4. Folds ─────────────────────────────────────────────────────────
    // The folds are there for what is in the whole recording: with a part
    // listed that moves, they would come and go.
    //
    // "Every window", when any window has a match, a low one included.
    let any_match = Memo::new(move |_| {
        let Some(file_id) = current_file.get() else {
            return false;
        };
        let min = min_conf();
        state.classifier.results().with(|r| {
            r.get(&classifier::run_key(state, file_id, method))
                .is_some_and(|run| {
                    let s = summary::summarise(run, min);
                    s.species_windows + s.not_species_windows + s.low_windows > 0
                })
        })
    });
    let any_listed = Memo::new(move |_| {
        summary.with(|s| {
            s.as_ref()
                .is_some_and(|s| s.species_windows + s.not_species_windows + s.low_windows > 0)
        })
    });
    let every_window = move || {
        any_match.get().then(|| {
            view! {
                <Fold name="windows" title="Every window".to_string()>
                    {move || if any_listed.get() {
                        window_table(state, method, current_file, part).into_any()
                    } else {
                        let text = match part_unread.get() {
                            true => coverage::NOT_ANALYSED,
                            false => "No matches in this part.",
                        };
                        view! { <div class="detection-status-note">{text}</div> }.into_any()
                    }}
                </Fold>
            }
        })
    };
    // "Keep as annotations": what Analyse found, as annotations.
    let to_keep = Memo::new(move |_| crate::kept::current::classifier_to_keep(state, method));
    let can_annotate = Memo::new(move |_| has_results.get() && to_keep.with(|k| k.count > 0));
    let annotate = move || {
        if !can_annotate.get() || busy_here() {
            return None;
        }
        let title = Signal::derive(|| "Keep as annotations".to_string());
        Some(view! {
            <Fold name="annotate" title=title>
                {keep_note(part, to_keep)}
                {annotate_body(state, method, merge, to_keep)}
            </Fold>
        })
    };

    // ── 5. The stored model, and the attribution ─────────────────────────
    let model = move || model_line(state, method, model_size, backbone, show_credits);

    view! {
        <div class="cd-classifier">
            {action_block(state, settings_open, primary, facts, progress, longest)}
            {action_notes}
            {settings}
            {live}
            {in_recording}
            <div class="cd-folds">
                {every_window}
                {annotate}
            </div>
            {model}
            // In a portal on <body>: the sidebar is hidden when closed on
            // phones, and the dialog must not go with it.
            {move || map_open.get().then(|| view! {
                <leptos::portal::Portal>
                    <SpeciesMapDialog open=map_open current_file=current_file method=method />
                </leptos::portal::Portal>
            })}
        </div>
    }
}
