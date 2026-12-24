//! Boxes round the insects, frogs, mammals and named sounds BirdNET+ V3.0
//! finds, for Birds and bats (`super::combined`). BirdNET+ V3.0 names a 3 s
//! window but gives no frequencies; `oversample_core::dsp::sound_box`
//! finds the most prominent sound in each stretch of neighbouring windows
//! with the same top class and gives its times and frequency range. The
//! model's steps of 1/3 s say when in the windows it heard the class
//! (`Score::heard`): the box is of a sound there, not of a louder one of
//! something else, and calls more than a second apart have a box each.
//!
//! Stretches are measured one at a time, with the page drawing in between, and
//! kept per file and channels read for this session. A stretch longer than
//! [`PIECE_S`] is measured in pieces of that length, each with a box of its
//! own.

use super::{boxes, run_key, summary, Method};
use crate::canvas::box_class::BoxClass;
use crate::canvas::overlays::LabelledBox;
use crate::channel_choice::{is_current, measured, MeasuredChannels};
use crate::state::store_fields::*;
use crate::state::{AppState, ClassifierStateStoreFields, DetectionMethod};
use leptos::prelude::*;
use leptos::task::spawn_local;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

/// Longest stretch measured at once, in seconds.
const PIECE_S: f64 = 30.0;

/// One stretch to measure: file and channels, top class, start and end in
/// seconds (as bits, to be a key).
type Key = (MeasuredChannels, u16, u64, u64);

/// A stretch BirdNET+ V3.0 named, with what the box shows.
#[derive(Clone, Debug, PartialEq)]
struct Stretch {
    key: Key,
    /// The sound to measure, in seconds: the stretch, and with the times
    /// heard the whole of its windows, which can be longer.
    from_s: f64,
    to_s: f64,
    /// When the class is heard in it. Empty: not known.
    heard: Vec<(f64, f64)>,
    label: String,
    class: BoxClass,
}

thread_local! {
    /// Per stretch, its boxes (none: nothing stood out).
    static FOUND: RefCell<HashMap<Key, Vec<LabelledBox>>> = RefCell::new(HashMap::new());
    /// A measuring task is running.
    static BUSY: Cell<bool> = const { Cell::new(false) };
    /// Bumped as boxes are found, so readers draw again.
    static VERSION: ArcRwSignal<u32> = ArcRwSignal::new(0);
}

fn version() -> ArcRwSignal<u32> {
    VERSION.with(|v| v.clone())
}

/// Forget the boxes of file `file`.
pub fn forget_file(file: u64) {
    FOUND.with(|f| f.borrow_mut().retain(|key, _| key.0.file != file));
    version().update(|v| *v = v.wrapping_add(1));
}

/// The stretches BirdNET+ V3.0 named with a class that is not a bird in the
/// channels now chosen of file `file`, split into pieces of at most
/// [`PIECE_S`]. Reactive.
fn stretches(state: AppState, file: u64) -> Vec<Stretch> {
    let min = super::min_confidence(state, Method::BirdNetV3);
    let run_key = run_key(state, file, Method::BirdNetV3);
    state.classifier.results().with(|m| {
        // Only a finished run: while windows arrive, a stretch grows and
        // would be measured again each time.
        let Some(run) = m.get(&run_key).filter(|r| r.complete) else {
            return Vec::new();
        };
        stretches_of(run, min, run_key.0)
    })
}

/// The stretches BirdNET+ V3.0's run `run` (of `channels`) named, from a
/// score of `min`, with a class that is not a bird, split into pieces of at
/// most [`PIECE_S`].
fn stretches_of(run: &super::ClassifierRun, min: f32, channels: MeasuredChannels) -> Vec<Stretch> {
    let is_bird = boxes::bird_test(&run.labels);
    let mut out = Vec::new();
    for s in summary::spans(run, min, true) {
        let Some(l) = run.labels.get(s.class as usize) else {
            continue;
        };
        if is_bird(s.class) {
            continue;
        }
        let label = format!("{} {:.2}", super::strips::display_name(l), s.best);
        let class = if l.is_sound {
            BoxClass::Noise
        } else {
            BoxClass::Animal
        };
        let mut t = s.start_s;
        while t < s.end_s - 1e-6 {
            let end = (t + PIECE_S).min(s.end_s);
            // Times before the first piece's start or after the last one's
            // end are in windows that reach over them.
            let (first, last) = (t == s.start_s, end >= s.end_s);
            let heard: Vec<(f64, f64)> = (s.heard.iter())
                .map(|&(a, b)| {
                    let a = if first { a } else { a.max(t) };
                    (a, if last { b } else { b.min(end) })
                })
                .filter(|(a, b)| a < b)
                .collect();
            // A piece in the middle in which it is not heard has no sound.
            if heard.is_empty() && !s.heard.is_empty() {
                t = end;
                continue;
            }
            let (mut from_s, mut to_s) = (t, end);
            if !heard.is_empty() {
                from_s = if first { s.reach.0.min(t) } else { t };
                to_s = if last { s.reach.1.max(end) } else { end };
            }
            out.push(Stretch {
                key: (channels, s.class, t.to_bits(), end.to_bits()),
                from_s,
                to_s,
                heard,
                label: label.clone(),
                class,
            });
            t = end;
        }
    }
    out
}

/// The sound boxes of BirdNET+ V3.0's finished run `run` of `channels` of
/// `source` (at sample rate `rate`), from a score of `min`, measured one
/// stretch at a time with the page drawing in between. `progress` gets the
/// part done, 0 to 1. `None` once `alive` is false. Nothing is kept for the
/// Call detection tab.
pub async fn boxes_of_run(
    source: &dyn oversample_core::audio::source::AudioSource,
    channels: MeasuredChannels,
    rate: u32,
    run: &super::ClassifierRun,
    min: f32,
    progress: impl Fn(f64),
    alive: impl Fn() -> bool,
) -> Option<Vec<LabelledBox>> {
    let todo = stretches_of(run, min, channels);
    let n = todo.len().max(1) as f64;
    let mut out = Vec::new();
    for (i, s) in todo.iter().enumerate() {
        crate::web_util::yield_now().await;
        if !alive() {
            return None;
        }
        out.extend(measure_one(source, channels, rate, s).await);
        progress((i + 1) as f64 / n);
    }
    alive().then_some(out)
}

/// The boxes of stretch `s` of `channels`: the most prominent sound in it, or
/// at the times its class is heard.
async fn measure_one(
    source: &dyn oversample_core::audio::source::AudioSource,
    channels: MeasuredChannels,
    rate: u32,
    s: &Stretch,
) -> Vec<LabelledBox> {
    use oversample_core::dsp::sound_box::{estimate, estimate_heard};
    let band = super::quiet::model_band(Method::BirdNetV3);
    let at = (s.from_s * rate as f64).round() as u64;
    let len = ((s.to_s - s.from_s) * rate as f64).round() as usize;
    let read =
        crate::audio::streaming_source::read_region_ready(source, channels.view, at, len).await;
    let samples = read.unwrap_or_default();
    let boxes = if s.heard.is_empty() {
        estimate(&samples, rate, band).into_iter().collect()
    } else {
        let heard: Vec<_> = (s.heard.iter())
            .map(|(a, b)| (a - s.from_s, b - s.from_s))
            .collect();
        estimate_heard(&samples, rate, band, &heard)
    };
    (boxes.into_iter())
        .map(|b| LabelledBox {
            t0: s.from_s + b.start_s,
            t1: s.from_s + b.end_s,
            f0: b.lo_hz as f64,
            f1: b.hi_hz as f64,
            label: s.label.clone(),
            class: s.class,
        })
        .collect()
}

/// The boxes found so far on the current file. Reactive.
pub fn boxes(state: AppState) -> Vec<LabelledBox> {
    let Some(file) = state.current_file_id_tracked() else {
        return Vec::new();
    };
    version().track();
    let want = stretches(state, file);
    FOUND.with(|f| {
        let f = f.borrow();
        want.iter()
            .filter_map(|s| f.get(&s.key))
            .flatten()
            .cloned()
            .collect()
    })
}

/// True when every stretch of file `file` has been measured (with boxes or
/// none). Reactive.
pub fn all_measured(state: AppState, file: u64) -> bool {
    version().track();
    let want = stretches(state, file);
    FOUND.with(|f| {
        let f = f.borrow();
        want.iter().all(|s| f.contains_key(&s.key))
    })
}

/// Measure the current file's stretches that have no box yet, while the
/// Call detection tab shows Birds and bats.
pub fn measure_when_shown(state: AppState) {
    Effect::new(move || {
        version().track();
        if state.call_detection.method().get() != DetectionMethod::Combined {
            return;
        }
        let Some(file) = state.current_file_id_tracked() else {
            return;
        };
        if state.classifier.run().with(|r| r.is_busy()) {
            return;
        }
        let todo: Vec<Stretch> = stretches(state, file)
            .into_iter()
            .filter(|s| FOUND.with(|f| !f.borrow().contains_key(&s.key)))
            .collect();
        if todo.is_empty() || BUSY.with(|b| b.get()) {
            return;
        }
        measure(state, measured(state, file), todo);
    });
}

/// Measure `todo`, stretches of `channels`.
fn measure(state: AppState, channels: MeasuredChannels, todo: Vec<Stretch>) {
    let found = state.library.files().with_untracked(|files| {
        files
            .iter()
            .find(|f| f.id == channels.file)
            .map(|f| (f.audio.source.clone(), f.audio.sample_rate))
    });
    let Some((source, rate)) = found else {
        return;
    };
    BUSY.with(|b| b.set(true));
    spawn_local(async move {
        for s in todo {
            crate::web_util::yield_now().await;
            if !is_current(state, channels) {
                break;
            }
            let labelled = measure_one(&*source, channels, rate, &s).await;
            if !state.file_has_source(channels.file, &source) {
                break;
            }
            FOUND.with(|f| f.borrow_mut().insert(s.key, labelled));
            version().update(|v| *v = v.wrapping_add(1));
        }
        BUSY.with(|b| b.set(false));
        // Stretches added while this ran are measured on the next change;
        // bump once more so the Effect looks again.
        version().update(|v| *v = v.wrapping_add(1));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classifier::types::{parse_labels, WindowScores};
    use crate::classifier::{catalog, ClassifierRun, Score};
    use std::sync::Arc;

    /// `n` windows of 3 s every 1.5 s that name a cricket, heard in `steps`.
    fn stretches(n: usize, steps: u16) -> Vec<Stretch> {
        let run = ClassifierRun {
            method: Method::BirdNetV3,
            region: None,
            backbone: &catalog::BACKBONE,
            head: None,
            source_rate: 48_000,
            model_rate: 32_000,
            window_secs: 3.0,
            step_secs: 1.5,
            spacing_secs: 1.5,
            labels: Arc::new(parse_labels("Gryllus campestris_Field Cricket\n")),
            windows: (0..n)
                .map(|i| WindowScores {
                    start_s: 1.5 * i as f64,
                    end_s: 1.5 * i as f64 + 3.0,
                    slot: i as u32,
                    live: false,
                    top: vec![Score {
                        heard: steps,
                        ..Score::new(0, 0.9)
                    }],
                })
                .collect(),
            whole_file: true,
            complete: true,
        };
        let channels = MeasuredChannels {
            file: 1,
            view: oversample_core::audio::source::ChannelView::MonoMix,
        };
        stretches_of(&run, 0.25, channels)
    }

    #[test]
    fn the_sound_measured_is_the_whole_of_the_windows() {
        let s = stretches(1, 0b0_0001_1000);
        assert_eq!(s.len(), 1);
        assert_eq!((s[0].from_s, s[0].to_s), (0.0, 3.0));
        assert_eq!(s[0].heard, [(1.0, 5.0 / 3.0)]);
    }

    #[test]
    fn a_long_stretch_has_the_heard_times_of_each_piece() {
        // 40 windows: 61.5 s.
        let s = stretches(40, 0b0_0001_0000);
        assert_eq!(s.len(), 3);
        assert_eq!((s[1].from_s, s[1].to_s), (30.0, 60.0));
        assert!(s[2].to_s == 61.5);
        for piece in &s {
            assert!(!piece.heard.is_empty());
            for h in &piece.heard {
                assert!(piece.from_s <= h.0 && h.1 <= piece.to_s);
            }
        }
        let all: usize = s.iter().map(|p| p.heard.len()).sum();
        assert!(all >= 40);
    }

    #[test]
    fn without_heard_times_the_stretch_is_measured() {
        let s = stretches(2, 0);
        assert_eq!(s.len(), 1);
        assert!(s[0].heard.is_empty());
        assert_eq!((s[0].from_s, s[0].to_s), (0.0, 4.5));
    }
}
