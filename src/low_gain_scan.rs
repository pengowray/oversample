//! Where each channel of a 32-bit float file was on a dual-ADC recorder's
//! low-gain ADC, over the whole file. Data analysis shows the result as its
//! Low-gain ADC rows, and Birds and bats as boxes and list rows; one scan
//! serves both. Results are kept per file and sample rate for this session.
//!
//! The scan reads the file twice, a piece at a time, letting the page draw in
//! between:
//! 1. Every channel, to measure its steps (`float_grid::StepSampler`).
//! 2. Only if a channel has two steps: those channels again, to find the
//!    stretches (`float_grid::LowGainScanner`).
//!
//! A scan stops when its file is no longer the current file, or when neither
//! the Data analysis tab, Birds and bats nor Regenerate of kept low-gain
//! stretches ([`ensure_asked`]) wants it; it starts again from the
//! beginning the next time [`ensure`] is called.

use crate::state::store_fields::*;
use crate::state::{AppState, DetectionMethod, LoadedFile, RightSidebarTab};
use leptos::prelude::*;
use leptos::task::spawn_local;
use oversample_core::audio::source::ChannelView;
pub use oversample_core::dsp::float_grid::LowGainChannel;
use oversample_core::dsp::float_grid::{FloatGridVerdict, LowGainScanner, StepSampler};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

/// Samples read per piece.
const PIECE: u64 = 1 << 19;
/// Progress is shown in steps of this many percent.
const PROGRESS_STEP: u32 = 5;

/// How far the scan of a file has got.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// Not started, or stopped part-way.
    NotStarted,
    /// Started, with no progress yet.
    Measuring,
    /// Running: the percent of the whole scan done. Pass 1 (every
    /// channel's steps) is the first half and pass 2 (the stretches) the
    /// second, so a file with no pass 2 goes from 50% to done.
    Checking(u32),
    /// Per channel.
    Done(Rc<Vec<LowGainChannel>>),
}

type Key = (u64, u32);

thread_local! {
    static DONE: RefCell<HashMap<Key, Rc<Vec<LowGainChannel>>>> = RefCell::new(HashMap::new());
    static RUNNING: RefCell<HashSet<Key>> = RefCell::new(HashSet::new());
    /// Bumped when a scan starts, finishes or stops.
    static VERSION: ArcRwSignal<u32> = ArcRwSignal::new(0);
    /// The file, rate and percent of the scan done.
    static PROGRESS: ArcRwSignal<Option<(Key, u32)>> = ArcRwSignal::new(None);
    /// Files whose scan Regenerate asked for: wanted while they are the
    /// current file, whichever tab is open.
    static ASKED: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
}

fn bump() {
    VERSION.with(|v| v.update(|n| *n = n.wrapping_add(1)));
}

/// Forget what was found in file `file`.
pub fn forget_file(file: u64) {
    DONE.with(|d| d.borrow_mut().retain(|(id, _), _| *id != file));
    bump();
}

/// True for a file the scan can read: 32-bit float with a known length.
pub fn applies(file: &LoadedFile) -> bool {
    let m = &file.audio.metadata;
    m.is_float
        && m.bits_per_sample == 32
        && m.zc_data.is_none()
        && file.audio.source.total_samples() > 0
        && !file.audio.source.length_is_estimated()
}

/// The result for file `file` at sample rate `rate`, once its scan has
/// finished. Reactive.
pub fn result(file: u64, rate: u32) -> Option<Rc<Vec<LowGainChannel>>> {
    VERSION.with(|v| v.track());
    DONE.with(|d| d.borrow().get(&(file, rate)).cloned())
}

/// How far the scan of file `file` at sample rate `rate` has got. Reactive,
/// and follows the progress of both passes.
pub fn status(file: u64, rate: u32) -> Status {
    if let Some(done) = result(file, rate) {
        return Status::Done(done);
    }
    let key = (file, rate);
    if !RUNNING.with(|r| r.borrow().contains(&key)) {
        return Status::NotStarted;
    }
    match PROGRESS.with(|p| p.get()) {
        Some((k, percent)) if k == key => Status::Checking(percent),
        _ => Status::Measuring,
    }
}

/// True while file `file` is the current file and the Data analysis tab, or
/// Birds and bats in the Call detection tab, wants its result.
fn wanted(state: AppState, file: u64) -> bool {
    if state.current_file_id() != Some(file) {
        return false;
    }
    if ASKED.with(|a| a.borrow().contains(&file)) {
        return true;
    }
    match state.panels.right_tab().get_untracked() {
        RightSidebarTab::Analysis => true,
        RightSidebarTab::CallDetection => {
            state.call_detection.method().get_untracked() == DetectionMethod::Combined
                && crate::classifier::combined::scans(state, file).of_whole()
        }
        _ => false,
    }
}

/// Start the scan of file `file` (the current file) unless it has finished
/// or is running at the file's present sample rate.
pub fn ensure(state: AppState, file: u64) {
    let found = state.library.files().with_untracked(|files| {
        files.iter().find(|f| f.id == file).and_then(|f| {
            applies(f).then(|| {
                (
                    f.audio.source.clone(),
                    f.audio.sample_rate,
                    f.audio.channels,
                )
            })
        })
    });
    let Some((source, rate, channels)) = found else {
        return;
    };
    let key = (file, rate);
    if DONE.with(|d| d.borrow().contains_key(&key)) || !RUNNING.with(|r| r.borrow_mut().insert(key))
    {
        return;
    }
    bump();
    spawn_local(async move {
        let started = js_sys::Date::now();
        let found = scan(state, file, &source, rate, channels).await;
        RUNNING.with(|r| r.borrow_mut().remove(&key));
        PROGRESS.with(|p| {
            if p.get_untracked().is_some_and(|(k, _)| k == key) {
                p.set(None);
            }
        });
        if let Some(found) = found {
            log::info!(
                "low-gain scan: {} channels, {:.1} s",
                channels,
                (js_sys::Date::now() - started) / 1000.0
            );
            DONE.with(|d| d.borrow_mut().insert(key, Rc::new(found)));
        }
        bump();
    });
}

/// Start the scan of file `file` (the current file) as [`ensure`] does, and
/// keep it going while the file is the current file, whichever tab is open.
/// For Regenerate of kept low-gain stretches.
pub fn ensure_asked(state: AppState, file: u64) {
    ASKED.with(|a| a.borrow_mut().insert(file));
    ensure(state, file);
}

/// Let the scan of file `file` stop again when no tab wants it.
pub fn stop_asking(file: u64) {
    ASKED.with(|a| a.borrow_mut().remove(&file));
}

/// `None` when the scan stopped part-way.
async fn scan(
    state: AppState,
    file: u64,
    source: &Arc<dyn oversample_core::audio::source::AudioSource>,
    rate: u32,
    channels: u32,
) -> Option<Vec<LowGainChannel>> {
    // Stops when no tab wants the result, and when the file gets another sound (a
    // recording's entry gets the whole recording).
    let wanted = || wanted(state, file) && state.file_has_source(file, source);
    let source = &**source;
    let total = source.total_samples();
    let view = |c: u32| {
        if channels == 1 {
            ChannelView::MonoMix
        } else {
            ChannelView::Channel(c)
        }
    };

    // Progress for the Data analysis tab, so its Bit depth group shows
    // that the whole file is being read from the start of pass 1, while
    // its figures still cover the analysed part.
    let key = (file, rate);
    let set_percent = |percent: u32| {
        let percent = percent / PROGRESS_STEP * PROGRESS_STEP;
        PROGRESS.with(|p| {
            if p.get_untracked() != Some((key, percent)) {
                p.set(Some((key, percent)));
            }
        })
    };
    let half_done = |at: u64| (at as f64 / total.max(1) as f64 * 50.0) as u32;
    set_percent(0);

    let started = js_sys::Date::now();
    // Pass 1: every channel's steps.
    let mut samplers: Vec<StepSampler> = (0..channels).map(|_| StepSampler::new(total)).collect();
    let views: Vec<ChannelView> = (0..channels).map(view).collect();
    let mut read = Reader::new(source, total);
    while let Some(piece) = read.next(&views).await {
        if !wanted() {
            return None;
        }
        for (sampler, Piece(samples, gap)) in samplers.iter_mut().zip(&piece) {
            sampler.push(samples);
            sampler.gap(*gap);
        }
        set_percent(half_done(read.at));
    }
    // One channel at a time, so only one copy of the kept samples is made.
    let read_secs = (js_sys::Date::now() - started) / 1000.0;
    let mut grids = Vec::with_capacity(channels as usize);
    let mut longest_detect = 0f64;
    for sampler in samplers {
        let at = js_sys::Date::now();
        grids.push(sampler.detect());
        longest_detect = longest_detect.max(js_sys::Date::now() - at);
        crate::web_util::yield_now().await;
        if !wanted() {
            return None;
        }
    }

    log::info!(
        "low-gain scan: steps read in {read_secs:.1} s, longest step measurement {longest_detect:.0} ms"
    );

    // Pass 2: the stretches of the channels with two steps, and of the
    // channels with one step that is a two-step channel's smaller step,
    // using that channel's steps. Pass 1 kept only part of each channel, so
    // a channel whose low-gain stretches were too short to show a second
    // step there is still checked in full.
    let two_steps = grids
        .iter()
        .find_map(|g| match (g.verdict, g.fine, g.coarse) {
            (FloatGridVerdict::TwoSteps, Some(fine), Some(coarse)) => {
                Some((fine.step, coarse.step))
            }
            _ => None,
        });
    let mut scanners: Vec<(usize, LowGainScanner)> = grids
        .iter()
        .enumerate()
        .filter_map(|(c, g)| {
            let (fine, coarse) = match (g.verdict, g.fine, g.coarse) {
                (FloatGridVerdict::TwoSteps, Some(fine), Some(coarse)) => (fine.step, coarse.step),
                (FloatGridVerdict::OneStep, Some(fine), _) => {
                    let (f, coarse) = two_steps?;
                    if (fine.step / f - 1.0).abs() >= 1e-3 {
                        return None;
                    }
                    (fine.step, coarse)
                }
                _ => return None,
            };
            Some((c, LowGainScanner::new(rate, fine, coarse)))
        })
        .collect();
    let mut stretches: Vec<Option<Vec<(f64, f64)>>> = vec![None; grids.len()];
    if !scanners.is_empty() {
        set_percent(50);
        let views: Vec<ChannelView> = scanners.iter().map(|(c, _)| view(*c as u32)).collect();
        let mut read = Reader::new(source, total);
        while let Some(piece) = read.next(&views).await {
            if !wanted() {
                return None;
            }
            for ((_, scanner), Piece(samples, gap)) in scanners.iter_mut().zip(&piece) {
                scanner.push(samples);
                scanner.gap(*gap);
            }
            set_percent(50 + half_done(read.at));
        }
        let secs = |n: u64| n as f64 / rate as f64;
        for (c, scanner) in scanners {
            stretches[c] = Some(
                scanner
                    .finish()
                    .into_iter()
                    .map(|r| (secs(r.start), secs(r.end)))
                    .collect(),
            );
        }
    }
    Some(
        grids
            .into_iter()
            .zip(stretches)
            .map(|(grid, stretches)| LowGainChannel { grid, stretches })
            .collect(),
    )
}

/// One view's samples in a piece, then the number of samples after them
/// that could not be read.
struct Piece(Vec<f32>, u64);

/// Reads views of the whole file a piece at a time.
struct Reader<'a> {
    source: &'a dyn oversample_core::audio::source::AudioSource,
    total: u64,
    at: u64,
}

impl<'a> Reader<'a> {
    fn new(source: &'a dyn oversample_core::audio::source::AudioSource, total: u64) -> Self {
        Reader {
            source,
            total,
            at: 0,
        }
    }

    /// The next piece of each view, after letting the page draw. `None` at
    /// the end of the file.
    async fn next(&mut self, views: &[ChannelView]) -> Option<Vec<Piece>> {
        if self.at >= self.total {
            return None;
        }
        crate::web_util::yield_now().await;
        let len = PIECE.min(self.total - self.at) as usize;
        let read =
            crate::audio::streaming_source::read_views_ready(self.source, views, self.at, len)
                .await
                .views;
        self.at += len as u64;
        Some(match read {
            None => views
                .iter()
                .map(|_| Piece(Vec::new(), len as u64))
                .collect(),
            Some(read) => read
                .into_iter()
                .map(|samples| {
                    let short = (len - samples.len().min(len)) as u64;
                    Piece(samples, short)
                })
                .collect(),
        })
    }
}
