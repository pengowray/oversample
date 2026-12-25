//! Boxes round the insects, frogs, mammals and named sounds BirdNET+ V3.0
//! finds, for Birds and bats (`super::combined`). BirdNET+ V3.0 names a 3 s
//! window but gives no frequencies; `oversample_core::dsp::sound_box`
//! finds the most prominent sound in each stretch of neighbouring windows
//! with the same top class and gives its times and frequency range. The
//! model's steps of 1/3 s say when in the windows it heard the class
//! (`Score::heard`): the box is of a sound there, not of a louder one of
//! something else, and calls more than a second apart have a box each. Its 7
//! frequency bands say about where it heard the class (`Score::bands`): of the
//! sounds at those times, the box is of one there, not of a louder one of
//! something else in another band.
//!
//! Stretches are measured one at a time, with the page drawing in between, and
//! kept per file and channels read for this session. A stretch longer than
//! [`PIECE_S`] is measured in pieces of that length. With the times heard, a
//! piece has a box for each call or none, and the first and last pieces reach to
//! the ends of their windows. Two stretches can then hear the same call: their
//! boxes of it are joined ([`join_same`]).

use super::parts::{has_windows, only_step, Length};
use super::{boxes, run_key, summary, Method};
use crate::canvas::box_class::BoxClass;
use crate::canvas::overlays::LabelledBox;
use crate::channel_choice::{is_current, measured, MeasuredChannels};
use crate::part_of::{self, PartOf};
use crate::state::store_fields::*;
use crate::state::{AppState, ClassifierStateStoreFields, DetectionMethod};
use leptos::prelude::*;
use leptos::task::spawn_local;
use oversample_ipc::classifier::V3_BANDS_HZ;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

/// Longest stretch measured at once, in seconds.
const PIECE_S: f64 = 30.0;

/// One stretch to measure: file and channels, top class, start and end in
/// seconds (as bits, to be a key), and the part of the recording whose
/// windows it is made of. The same stretch in the whole recording can have
/// other windows round it.
type Key = (MeasuredChannels, u16, u64, u64, PartOf);

/// A stretch BirdNET+ V3.0 named, with what the box shows.
#[derive(Clone, Debug, PartialEq)]
struct Stretch {
    key: Key,
    part: Part,
    name: String,
    /// The best confidence of its windows.
    best: f32,
    class: BoxClass,
}

/// The sound that is measured for a stretch.
#[derive(Clone, Debug, PartialEq)]
struct Part {
    /// Start and end in seconds: the stretch, and with the times heard the
    /// whole of its windows, which can be longer.
    from_s: f64,
    to_s: f64,
    /// When the class is heard in it. Empty: not known.
    heard: Vec<(f64, f64)>,
    /// The model's frequency bands it is heard in (`Score::bands`).
    bands: u8,
}

/// One box of a stretch: start and end in seconds, lowest and highest
/// frequency in Hz.
type Found = [f64; 4];

thread_local! {
    /// Per stretch, the part measured and its boxes (none: nothing stood out).
    /// The part changes when an Analyse or a reading adds windows.
    static FOUND: RefCell<HashMap<Key, (Part, Vec<Found>)>> = RefCell::new(HashMap::new());
    /// A measuring task is running.
    static BUSY: Cell<bool> = const { Cell::new(false) };
    /// Bumped as boxes are found, so readers draw again.
    static VERSION: ArcRwSignal<u32> = ArcRwSignal::new(0);
}

fn version() -> ArcRwSignal<u32> {
    VERSION.with(|v| v.clone())
}

/// Whether stretch `s` has been measured as it is now.
fn is_measured(found: &HashMap<Key, (Part, Vec<Found>)>, s: &Stretch) -> bool {
    found.get(&s.key).is_some_and(|(part, _)| *part == s.part)
}

/// Forget the boxes of file `file`.
pub fn forget_file(file: u64) {
    FOUND.with(|f| f.borrow_mut().retain(|key, _| key.0.file != file));
    version().update(|v| *v = v.wrapping_add(1));
}

/// The stretches BirdNET+ V3.0 named with a class that is not a bird in `part`
/// of the channels now chosen of file `file`, split into pieces of at most
/// [`PIECE_S`]. None before it has scored all of the part: while windows
/// arrive, a stretch grows and would be measured again each time. Reactive.
fn stretches(state: AppState, file: u64, part: PartOf) -> Vec<Stretch> {
    let method = Method::BirdNetV3;
    let min = super::min_confidence(state, method);
    let run_key = run_key(state, file, method);
    let Some(length) = Length::of(state, file) else {
        return Vec::new();
    };
    let window = method.window_secs();
    state.classifier.results().with(|m| {
        let Some(run) = m.get(&run_key) else {
            return Vec::new();
        };
        let step = match part {
            None if run.complete => run.step_secs,
            _ if has_windows(run, length, part, window, false) => window,
            _ => return Vec::new(),
        };
        let run = only_step(run, length, part, step, true);
        stretches_of(&run, min, (run_key.0, part))
    })
}

/// What Keep makes sets of on file `file`: the parts analysed under Birds and
/// bats, or the whole recording. Reactive.
fn sets(state: AppState, file: u64) -> Vec<PartOf> {
    let scans = super::combined::scans(state, file);
    match scans.sets() {
        [] => vec![None],
        sets => sets.to_vec(),
    }
}

/// The stretches BirdNET+ V3.0's run `run` (of these channels and this part)
/// named, from a score of `min`, with a class that is not a bird, split into pieces of at
/// most [`PIECE_S`].
fn stretches_of(
    run: &super::ClassifierRun,
    min: f32,
    (channels, part): (MeasuredChannels, PartOf),
) -> Vec<Stretch> {
    let is_bird = boxes::bird_test(&run.labels);
    let mut out = Vec::new();
    for s in summary::spans(run, min, true) {
        let Some(l) = run.labels.get(s.class as usize) else {
            continue;
        };
        if is_bird(s.class) {
            continue;
        }
        let name = super::strips::display_name(l).to_string();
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
                key: (channels, s.class, t.to_bits(), end.to_bits(), part),
                part: Part {
                    from_s,
                    to_s,
                    heard,
                    bands: bands_heard(run, s.class, from_s, to_s),
                },
                name: name.clone(),
                best: s.best,
                class,
            });
            t = end;
        }
    }
    out
}

/// The frequency bands (`Score::bands`) in which the windows of `run` that
/// reach into `from_s` to `to_s`, and have `class` as their best match, heard
/// it. 0 when that is not known for all of them.
fn bands_heard(run: &super::ClassifierRun, class: u16, from_s: f64, to_s: f64) -> u8 {
    let first = run.windows.partition_point(|w| w.end_s <= from_s);
    (run.windows[first..].iter())
        .take_while(|w| w.start_s < to_s)
        .filter_map(|w| w.top.first().filter(|t| t.class == class))
        .map(|t| t.bands)
        .reduce(|a, b| if a == 0 || b == 0 { 0 } else { a | b })
        .unwrap_or(0)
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
    let todo = stretches_of(run, min, (channels, None));
    let n = todo.len().max(1) as f64;
    let mut out = Vec::new();
    for (i, s) in todo.iter().enumerate() {
        crate::web_util::yield_now().await;
        if !alive() {
            return None;
        }
        let found = measure_one(source, channels, rate, &s.part).await;
        out.extend(found.into_iter().map(|b| (s, b)));
        progress((i + 1) as f64 / n);
    }
    alive().then(|| join_same(out))
}

/// Boxes and the stretches they are from, as they are drawn: two boxes of the
/// same class that share most of the shorter one's time and some of its
/// frequencies are one, with the better confidence.
fn join_same(mut found: Vec<(&Stretch, Found)>) -> Vec<LabelledBox> {
    found.sort_by(|(_, a), (_, b)| a[0].total_cmp(&b[0]));
    let mut out: Vec<(&Stretch, Found)> = Vec::new();
    for (s, b) in found {
        let same = out.iter_mut().rev().take(8).find(|(t, a)| {
            let shared = a[1].min(b[1]) - a[0].max(b[0]);
            t.key.1 == s.key.1
                && shared > 0.5 * (a[1] - a[0]).min(b[1] - b[0])
                && a[2] < b[3]
                && b[2] < a[3]
        });
        match same {
            Some((t, a)) => {
                *a = [
                    a[0].min(b[0]),
                    a[1].max(b[1]),
                    a[2].min(b[2]),
                    a[3].max(b[3]),
                ];
                if s.best > t.best {
                    *t = s;
                }
            }
            None => out.push((s, b)),
        }
    }
    out.into_iter()
        .map(|(s, [t0, t1, f0, f1])| LabelledBox {
            t0,
            t1,
            f0,
            f1,
            label: format!("{} {:.2}", s.name, s.best),
            class: s.class,
        })
        .collect()
}

/// The boxes in `part` of `channels`: of the most prominent sound, or of the
/// sounds at the times and frequencies the class is heard.
async fn measure_one(
    source: &dyn oversample_core::audio::source::AudioSource,
    channels: MeasuredChannels,
    rate: u32,
    s: &Part,
) -> Vec<Found> {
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
        let at_hz: Vec<_> = (V3_BANDS_HZ.iter().enumerate())
            .filter(|(k, _)| s.bands >> k & 1 == 1)
            .map(|(_, &hz)| hz)
            .collect();
        estimate_heard(&samples, rate, band, &heard, &at_hz)
    };
    (boxes.into_iter())
        .map(|b| {
            let (from, to) = (s.from_s + b.start_s, s.from_s + b.end_s);
            [from, to, b.lo_hz as f64, b.hi_hz as f64]
        })
        .collect()
}

/// The boxes found so far on the current file. Reactive.
pub fn boxes(state: AppState) -> Vec<LabelledBox> {
    let Some(file) = state.current_file_id_tracked() else {
        return Vec::new();
    };
    let whole = boxes_in(state, file, None);
    if !whole.is_empty() {
        return whole;
    }
    let sets = sets(state, file).into_iter().filter(Option::is_some);
    sets.flat_map(|part| boxes_in(state, file, part)).collect()
}

/// The boxes found so far that are at least partly in `part` of file `file`.
/// Reactive.
pub fn boxes_in(state: AppState, file: u64, part: PartOf) -> Vec<LabelledBox> {
    version().track();
    let want = stretches(state, file, part);
    let mut out = FOUND.with(|f| {
        let f = f.borrow();
        // A stretch that is to be measured again keeps its boxes until then.
        let found = want.iter().filter_map(|s| Some((s, &f.get(&s.key)?.1)));
        join_same(
            found
                .flat_map(|(s, b)| b.iter().map(move |b| (s, *b)))
                .collect(),
        )
    });
    if let (Some(part), Some(length)) = (part, Length::of(state, file)) {
        let (from, to) = part_of::secs(part, length.rate);
        out.retain(|b| b.t0 < to && b.t1 > from);
    }
    out
}

/// True when every stretch in `part` of file `file` has been measured (with
/// boxes or none). Reactive.
pub fn all_measured(state: AppState, file: u64, part: PartOf) -> bool {
    version().track();
    let want = stretches(state, file, part);
    FOUND.with(|f| {
        let f = f.borrow();
        want.iter().all(|s| is_measured(&f, s))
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
        let mut parts = sets(state, file);
        if !parts.contains(&None) {
            parts.push(None);
        }
        let todo: Vec<Stretch> = parts
            .into_iter()
            .flat_map(|part| stretches(state, file, part))
            .filter(|s| FOUND.with(|f| !is_measured(&f.borrow(), s)))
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
            let boxes = measure_one(&*source, channels, rate, &s.part).await;
            if !state.file_has_source(channels.file, &source) {
                break;
            }
            FOUND.with(|f| f.borrow_mut().insert(s.key, (s.part, boxes)));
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
    fn cricket_run(n: usize, steps: u16) -> ClassifierRun {
        let labels = Arc::new(parse_labels("Gryllus campestris_Field Cricket\n"));
        boxes::set_v3_birds(labels.clone(), vec![false]);
        ClassifierRun {
            method: Method::BirdNetV3,
            region: None,
            backbone: &catalog::BACKBONE,
            head: None,
            source_rate: 48_000,
            model_rate: 32_000,
            window_secs: 3.0,
            step_secs: 1.5,
            spacing_secs: 1.5,
            labels,
            windows: (0..n)
                .map(|i| WindowScores {
                    start_s: 1.5 * i as f64,
                    end_s: 1.5 * i as f64 + 3.0,
                    slot: i as u32,
                    live: false,
                    top: vec![Score {
                        heard: steps,
                        bands: 0b110_0000,
                        ..Score::new(0, 0.9)
                    }],
                })
                .collect(),
            whole_file: true,
            asked: Default::default(),
            complete: true,
        }
    }

    /// The stretches of [`cricket_run`].
    fn stretches(n: usize, steps: u16) -> Vec<Stretch> {
        let channels = MeasuredChannels {
            file: 1,
            view: oversample_core::audio::source::ChannelView::MonoMix,
        };
        stretches_of(&cricket_run(n, steps), 0.25, (channels, None))
    }

    #[test]
    fn the_sound_measured_is_the_whole_of_the_windows() {
        let s = stretches(1, 0b0_0001_1000);
        assert_eq!(s.len(), 1);
        assert_eq!((s[0].part.from_s, s[0].part.to_s), (0.0, 3.0));
        let [(from, to)] = s[0].part.heard[..] else {
            panic!("{:?}", s[0].part.heard);
        };
        assert!(from == 1.0 && (to - 5.0 / 3.0).abs() < 1e-9);
        assert_eq!(s[0].part.bands, 0b110_0000);
    }

    #[test]
    fn the_bands_are_those_of_the_windows_that_reach_into_a_piece() {
        let mut run = cricket_run(4, 0b0_0001_0000);
        for (w, bands) in run.windows.iter_mut().zip([0b1, 0b10, 0b100, 0]) {
            w.top[0].bands = bands;
        }
        // The windows start at 0, 1.5, 3 and 4.5 s.
        assert_eq!(bands_heard(&run, 0, 0.0, 1.5), 0b1);
        assert_eq!(bands_heard(&run, 0, 1.0, 4.0), 0b111);
        // Not known for the last one.
        assert_eq!(bands_heard(&run, 0, 3.0, 6.0), 0);
        assert_eq!(bands_heard(&run, 1, 0.0, 1.5), 0);
    }

    #[test]
    fn a_long_stretch_has_the_heard_times_of_each_piece() {
        // 40 windows: 61.5 s.
        let s = stretches(40, 0b0_0001_0000);
        assert_eq!(s.len(), 3);
        assert_eq!((s[1].part.from_s, s[1].part.to_s), (30.0, 60.0));
        assert!(s[2].part.to_s == 61.5);
        for piece in &s {
            assert!(!piece.part.heard.is_empty());
            for h in &piece.part.heard {
                assert!(piece.part.from_s <= h.0 && h.1 <= piece.part.to_s);
            }
        }
        let all: usize = s.iter().map(|p| p.part.heard.len()).sum();
        assert!(all >= 40);
    }

    #[test]
    fn without_heard_times_the_stretch_is_measured() {
        let s = stretches(2, 0);
        assert_eq!(s.len(), 1);
        assert!(s[0].part.heard.is_empty());
        assert_eq!((s[0].part.from_s, s[0].part.to_s), (0.0, 4.5));
    }

    #[test]
    fn one_call_that_two_stretches_hear_has_one_box() {
        let two = stretches(1, 0b0_0001_0000);
        let better = Stretch {
            best: 0.95,
            ..two[0].clone()
        };
        let boxes = join_same(vec![
            (&two[0], [2.0, 2.6, 4000.0, 5000.0]),
            (&better, [2.1, 2.7, 4200.0, 5200.0]),
            // A later call, and one in another band.
            (&two[0], [2.68, 3.4, 4000.0, 5000.0]),
            (&two[0], [2.0, 2.6, 900.0, 1500.0]),
        ]);
        assert_eq!(boxes.len(), 3);
        let joined = boxes.iter().find(|b| b.t1 == 2.7).unwrap();
        assert_eq!((joined.t0, joined.f0, joined.f1), (2.0, 4000.0, 5200.0));
        assert_eq!(joined.label, "Field Cricket 0.95");
    }

    #[test]
    fn a_stretch_whose_heard_times_change_is_measured_again() {
        let (old, new) = (stretches(2, 0b0_0001_0000), stretches(2, 0b0_0000_1000));
        assert_eq!(old[0].key, new[0].key);
        let found = HashMap::from([(old[0].key, (old[0].part.clone(), Vec::new()))]);
        assert!(is_measured(&found, &old[0]) && !is_measured(&found, &new[0]));
    }
}
