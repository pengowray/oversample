//! What the sets next to a new one already have.
//!
//! A classifier's windows and the bird boxes reach over the edges of a part.
//! Two parts that touch and are analysed one after the other are one set
//! (`crate::part_of::Parts`), but a part that is kept next to a set from
//! before (the file was closed in between, or the set came from Google Drive)
//! has the window over their edge a second time. Keep and Regenerate leave
//! out of a set what a neighbouring set of the same program has, when both read
//! the same channels of the recording.
//!
//! Only the same window counts, not another one at the same time: near the
//! edges of a part a window's annotation is longer than the step, so the
//! annotations of two sets a few seconds apart can overlap. A box counts when
//! the other set's box has almost all of its time. A longer one stays whole.
//!
//! The parts of one Keep are at least a window apart, so they share no window,
//! but the same box can be in two of them. Regenerate keeps such a box
//! ([`Beside::sets_of_kept`]).

use super::makers::{self, ClassifierSettings};
use super::{record, same_sound, ChannelsRead, GeneratedEntry, KeptRecords};
use crate::annotations::{Annotation, AnnotationKind};
use crate::classifier::combined::FoundBox;
use crate::classifier::types::SAME_WINDOW_S;
use crate::classifier::{parts, Method};
use crate::part_of;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use std::collections::HashMap;

struct Area {
    time: (f64, f64),
    /// `None`: all frequencies.
    freq: Option<(f64, f64)>,
    label: Option<String>,
}

/// A box can start this much earlier or end this much later than the other
/// set's, both together, and still be the same one. In seconds.
const SAME_BOX_S: f64 = 0.5;

/// A kept set next to new ones.
struct Near {
    /// The part it is of, in seconds.
    part: (f64, f64),
    /// The step between its windows. `None` when it has windows of other steps
    /// too, or when that is not known.
    step_s: Option<f64>,
    areas: Vec<Area>,
}

impl Near {
    /// It has the window of `method` at the time `window` (seconds, up to the
    /// end of the recording), whose annotation is named `label`.
    fn has_window(&self, method: Method, window: (f64, f64), label: &str) -> bool {
        let (start, end) = window;
        // Each window's annotation has the window's middle, also at the edges.
        // One that goes past the end of the recording can have less than half
        // of its sound: its annotation goes to the end.
        let inside = (start + method.window_secs() / 2.0).min(end - SAME_WINDOW_S);
        // Without a step, an annotation there can be another window's. The same
        // window has the same name.
        let may_be = |a: &Area| match self.step_s {
            Some(step) => parts::on_step(method, step, start),
            None => a.label.as_deref().map(name) == Some(label),
        };
        start < self.part.1
            && end > self.part.0
            && (self.areas.iter()).any(|a| a.time.0 <= inside && inside < a.time.1 && may_be(a))
    }
}

/// The sets next to new ones.
#[derive(Default)]
pub struct Beside {
    sets: Vec<Near>,
    /// The annotations of the set itself, when it is made again.
    own: Vec<Area>,
}

impl Beside {
    /// Those of file `file` beside the sets `ids`, which are of one program
    /// with [`super::one_set_per_sound`] and of the channels `read` of a
    /// recording with this sample rate. Reactive.
    pub fn sets(state: AppState, file: u64, ids: &[String], read: (&ChannelsRead, u32)) -> Self {
        state.annotations.store().with(|s| {
            s.get(file)
                .map(|set| Self::among(&set.annotations, &set.generated, ids, read))
                .unwrap_or_default()
        })
    }

    /// Those of file `file` beside the kept set `id`, which is made again.
    /// A box that the set has stays in it, also when another set has it.
    /// Reactive.
    pub fn sets_of_kept(state: AppState, file: u64, id: &str, read: (&ChannelsRead, u32)) -> Self {
        state.annotations.store().with(|s| {
            s.get(file)
                .map(|set| Self::among_kept(&set.annotations, &set.generated, id, read))
                .unwrap_or_default()
        })
    }

    fn among_kept(
        annotations: &[Annotation],
        generated: &KeptRecords,
        id: &str,
        read: (&ChannelsRead, u32),
    ) -> Self {
        let is_own = |a: &&Annotation| record::auto_value(a).is_some_and(|value| value == id);
        Self {
            own: annotations.iter().filter(is_own).filter_map(area).collect(),
            ..Self::among(annotations, generated, &[id.to_string()], read)
        }
    }

    fn among(
        annotations: &[Annotation],
        generated: &KeptRecords,
        ids: &[String],
        (read, rate): (&ChannelsRead, u32),
    ) -> Self {
        // Nothing is beside the whole recording.
        let programs: Vec<_> = ids.iter().map(|id| part_of::split_id(id)).collect();
        if programs.iter().any(|(_, part)| part.is_none()) {
            return Self::default();
        }
        let near = |id: &str| {
            let (program, part) = part_of::split_id(id);
            if !programs.iter().any(|(p, _)| *p == program)
                || ids.iter().any(|new| same_sound(new, id))
            {
                return None;
            }
            let record = match generated.record_for(id, annotations) {
                Some(GeneratedEntry::Record(r)) => Some(r),
                _ => None,
            };
            // A set whose record does not say which channels it is of counts.
            let channels = record.and_then(|r| r.channels_read());
            if channels.is_some_and(|c| c != *read) {
                return None;
            }
            // Its windows had another length before a time expansion correction.
            let then = record.and_then(|r| r.sample_rate_hz);
            if then.is_some_and(|then| then != rate) {
                return None;
            }
            let settings = record.and_then(|r| makers::read::<ClassifierSettings>(&r.settings));
            Some(Near {
                part: part_of::secs(part?, rate),
                step_s: (settings.filter(|s| !s.unfinished && s.step_s > 0.0)).map(|s| s.step_s),
                areas: Vec::new(),
            })
        };
        let mut sets: HashMap<String, Option<Near>> = HashMap::new();
        for a in annotations {
            let Some(id) = record::auto_value(a) else {
                continue;
            };
            let set = sets.entry(id).or_insert_with_key(|id| near(id));
            if let Some(set) = set {
                set.areas.extend(area(a));
            }
        }
        Self {
            sets: sets.into_values().flatten().collect(),
            own: Vec::new(),
        }
    }

    /// One of them has the window of `method` at the time `window` (seconds, up
    /// to the end of the recording), whose annotation is named `label`.
    pub fn has_window(&self, method: Method, window: (f64, f64), label: &str) -> bool {
        (self.sets.iter()).any(|set| set.has_window(method, window, label))
    }

    /// One of them has the box `b`, and the set itself did not have it: the
    /// same name, at least half of the smaller one's frequencies in both, and
    /// almost no time that only `b` has ([`SAME_BOX_S`]). The part that a set
    /// is of can change where a box over its edge starts or ends.
    pub fn has_box(&self, b: &FoundBox) -> bool {
        let shared = |a: (f64, f64), b: (f64, f64)| a.1.min(b.1) - a.0.max(b.0);
        let same_time = |a: (f64, f64)| {
            let (both, all) = (shared(a, (b.t0, b.t1)), b.t1 - b.t0);
            both > 0.0 && all - both <= SAME_BOX_S.min(all / 2.0)
        };
        let same_freq = |a: (f64, f64)| {
            let both = shared(a, (b.f0, b.f1));
            both > 0.0 && both * 2.0 >= (a.1 - a.0).min(b.f1 - b.f0)
        };
        let is = |a: &Area| {
            same_time(a.time)
                && a.freq.is_none_or(same_freq)
                && a.label.as_deref().map(name) == Some(name(&b.label))
        };
        (self.sets.iter()).any(|set| set.areas.iter().any(is)) && !self.own.iter().any(is)
    }
}

/// `None` for an annotation that is not of a time and a frequency range.
fn area(a: &Annotation) -> Option<Area> {
    match &a.kind {
        AnnotationKind::Region(r) => Some(Area {
            time: (r.time_start, r.time_end),
            freq: r.freq_low.zip(r.freq_high),
            label: r.label.clone(),
        }),
        _ => None,
    }
}

/// A label without its confidence: "European Robin 0.60".
fn name(label: &str) -> &str {
    match label.rsplit_once(' ') {
        Some((name, number)) if number.parse::<f32>().is_ok() => name,
        _ => label,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::box_class::BoxClass;

    fn kept(id: &str, time: (f64, f64), freq: Option<(f64, f64)>, label: &str) -> Annotation {
        serde_json::from_value(serde_json::json!({
            "id": "a", "type": "Region", "time_start": time.0, "time_end": time.1,
            "freq_low": freq.map(|f| f.0), "freq_high": freq.map(|f| f.1), "label": label,
            "tags": [format!("auto={id}")], "created_at": "", "modified_at": "",
        }))
        .unwrap()
    }

    fn channel(number: u32) -> ChannelsRead {
        ChannelsRead {
            channels: vec![number],
            mix: None,
        }
    }

    /// The record of a set of `part` (samples at 1000 a second) of `method`,
    /// with a window every `step_s`.
    fn record_of(
        program: &str,
        method: Method,
        part: (u64, u64),
        step_s: f64,
        number: u32,
    ) -> super::super::KeptRecord {
        let settings = ClassifierSettings {
            method: Some(method),
            step_s,
            ..Default::default()
        };
        super::super::KeptRecord::new(
            (program, Some(part)),
            "",
            1000,
            &channel(number),
            Default::default(),
            record::to_file_value(&settings),
        )
    }

    /// It has the window of BirdNET V2.4 that starts at `start`.
    fn has(beside: &Beside, start: f64, label: &str) -> bool {
        beside.has_window(Method::BirdNet, (start, start + 3.0), label)
    }

    /// What is beside the set `id` of channel 6, with only `first` kept.
    fn beside(first: &Annotation, generated: &KeptRecords, id: &str) -> Beside {
        let ids = [id.to_string()];
        let first = std::slice::from_ref(first);
        Beside::among(first, generated, &ids, (&channel(6), 1000))
    }

    /// At 1000 samples a second: 0 to 10 s was kept, with the window from 9
    /// to 12 s.
    #[test]
    fn the_window_over_an_edge_is_in_the_set_that_was_first() {
        let first = kept("birdnet@0-10000", (9.0, 12.0), None, "Song thrush 0.91");
        let has = |id: &str, start: f64| {
            let beside = beside(&first, &KeptRecords::default(), id);
            has(&beside, start, "Song thrush")
        };
        assert!(has("birdnet@10000-20000", 9.0));
        assert!(!has("birdnet@10000-20000", 12.0));
        for other in [
            // Its own set, and those that a Keep takes out.
            "birdnet@0-10000",
            "birdnet@5000-20000",
            "birdnet",
            // Another program.
            "birdnet-v3@10000-20000",
        ] {
            assert!(!has(other, 9.0), "{other}");
        }
    }

    /// 1 to 10.4 s and 14.2 to 21 s, with a window every second. The last
    /// window of the first part is from 10 to 13 s, with an annotation from 11
    /// to 13 s. The first one of the second part is from 12 to 15 s, with an
    /// annotation from 12 to 14 s, over the middle of the other.
    #[test]
    fn another_window_at_the_same_time_is_not_the_same_window() {
        let (first, second) = ("birdnet@1000-10400", "birdnet@14200-21000");
        let last = |to: f64| kept(first, (11.0, to), None, "Song thrush 0.91");
        let next = kept(second, (12.0, 14.0), None, "Wren 0.72");
        let mut records = KeptRecords::default();
        for part in [(1000, 10_400), (14_200, 21_000)] {
            records.put(record_of("birdnet", Method::BirdNet, part, 1.0, 6));
        }
        let read = &channel(6);
        for records in [&records, &KeptRecords::default()] {
            // Keep of one, with the other there.
            let keep = |id: &str, there: &Annotation| beside(there, records, id);
            assert!(!has(&keep(first, &next), 10.0, "Song thrush"));
            assert!(!has(&keep(second, &last(13.0)), 12.0, "Wren"));
            // Regenerate, also after an edit, and after the annotation was
            // deleted.
            for set in [
                vec![last(13.0), next.clone()],
                vec![last(11.9), next.clone()],
                vec![next.clone()],
            ] {
                let again = Beside::among_kept(&set, records, first, (read, 1000));
                assert!(!has(&again, 10.0, "Song thrush"));
            }
        }
    }

    /// 0 to 10 s was kept with a window every 3 s, the last one from 9 to 12 s.
    /// The next part has a window every second.
    #[test]
    fn a_window_of_a_step_that_the_other_set_does_not_have() {
        let first = kept("birdnet@0-10000", (9.0, 12.0), None, "Song thrush 0.91");
        let has = |step_s: f64, start: f64| {
            let mut records = KeptRecords::default();
            let part = (0, 10_000);
            records.put(record_of("birdnet", Method::BirdNet, part, step_s, 6));
            let beside = beside(&first, &records, "birdnet@10000-20000");
            has(&beside, start, "Song thrush")
        };
        assert!(has(3.0, 9.0));
        assert!(!has(3.0, 8.0) && has(1.0, 8.0));
    }

    /// The analysis of 0 to 10 s was stopped, so the set's step does not say
    /// which windows it has. Its annotation is over the middle of the window
    /// from 8 to 11 s too.
    #[test]
    fn a_window_that_an_unfinished_set_does_not_have() {
        let first = kept("birdnet@0-10000", (9.0, 12.0), None, "Song thrush 0.91");
        let settings = ClassifierSettings {
            method: Some(Method::BirdNet),
            step_s: 1.0,
            unfinished: true,
            ..Default::default()
        };
        let mut records = KeptRecords::default();
        records.put(super::super::KeptRecord::new(
            ("birdnet", Some((0, 10_000))),
            "",
            1000,
            &channel(6),
            Default::default(),
            record::to_file_value(&settings),
        ));
        for records in [&records, &KeptRecords::default()] {
            let beside = beside(&first, records, "birdnet@10000-20000");
            assert!(has(&beside, 9.0, "Song thrush"));
            assert!(!has(&beside, 8.0, "Wren"));
        }
    }

    /// The recording is 22.2 s long, so the window from 21 s has 1.2 s of
    /// sound: less than half of its length.
    #[test]
    fn the_last_window_goes_past_the_end_of_the_recording() {
        let first = kept("birdnet@0-21500", (21.0, 22.2), None, "Song thrush 0.91");
        let mut records = KeptRecords::default();
        records.put(record_of("birdnet", Method::BirdNet, (0, 21_500), 3.0, 6));
        let beside = beside(&first, &records, "birdnet@21550-22200");
        assert!(beside.has_window(Method::BirdNet, (21.0, 22.2), "Song thrush"));
    }

    /// The set that was first is from before a time expansion correction.
    #[test]
    fn a_set_of_another_sample_rate_is_not_beside() {
        let first = kept("birdnet@0-10000", (9.0, 12.0), None, "Song thrush 0.91");
        let mut records = KeptRecords::default();
        records.put(record_of("birdnet", Method::BirdNet, (0, 10_000), 3.0, 6));
        let ids = ["birdnet@10000-20000".to_string()];
        for (rate, is) in [(1000, true), (10_000, false)] {
            let first = std::slice::from_ref(&first);
            let beside = Beside::among(first, &records, &ids, (&channel(6), rate));
            assert_eq!(!beside.sets.is_empty(), is, "{rate}");
        }
    }

    fn found((t0, t1): (f64, f64), f0: f64, label: &str) -> FoundBox {
        FoundBox {
            t0,
            t1,
            f0,
            f1: f0 + 4000.0,
            label: label.into(),
            scientific: None,
            class: BoxClass::Animal,
        }
    }

    #[test]
    fn a_set_made_again_has_the_boxes_it_had() {
        let robin = |id: &str| kept(id, (10.5, 12.5), None, "European Robin 0.60");
        let annotations = [robin("birdnet@0-10000"), robin("birdnet@13000-20000")];
        let again =
            |set: &[Annotation]| {
                let none = KeptRecords::default();
                Beside::among_kept(set, &none, "birdnet@0-10000", (&channel(6), 1000))
                    .has_box(&found((10.5, 12.5), 2000.0, "European Robin 0.60"))
            };
        assert!(!again(&annotations) && again(&annotations[1..]));
    }

    /// The set that was first is of channel 5 or of channel 6.
    #[test]
    fn a_set_of_other_channels_is_not_beside() {
        let first = kept("birdnet@0-10000", (9.0, 12.0), None, "Song thrush 0.91");
        for number in [5, 6] {
            let mut generated = KeptRecords::default();
            let part = (0, 10_000);
            generated.put(record_of("birdnet", Method::BirdNet, part, 3.0, number));
            let next = beside(&first, &generated, "birdnet@10000-20000");
            let has = has(&next, 9.0, "Song thrush");
            assert_eq!(has, number == 6, "channel {number}");
        }
    }

    #[test]
    fn a_box_over_an_edge_is_known_by_its_name_and_place() {
        let first = kept(
            "birds-and-bats@0-10000",
            (9.0, 11.0),
            Some((2000.0, 6000.0)),
            "European Robin 0.60",
        );
        let none = KeptRecords::default();
        let beside = beside(&first, &none, "birds-and-bats@10000-20000");
        let has = |time: (f64, f64), f0: f64, label: &str| beside.has_box(&found(time, f0, label));
        // The score can be another one, and the box a little shorter or longer.
        assert!(has((9.5, 11.0), 2100.0, "European Robin 0.72"));
        assert!(has((9.5, 11.3), 2100.0, "European Robin 0.72"));
        assert!(!has((9.5, 11.0), 2100.0, "Wren 0.72"));
        assert!(!has((10.8, 13.0), 2100.0, "European Robin 0.72"));
        assert!(!has((9.5, 11.0), 5500.0, "European Robin 0.72"));
    }

    /// The set that was first has only the start or the end of a long sound.
    #[test]
    fn a_long_box_that_the_other_set_has_a_piece_of_is_kept() {
        for (there, new) in [((8.46, 12.0), (8.46, 37.5)), ((6.0, 16.5), (1.5, 13.5))] {
            let label = "House Cricket 0.90";
            let first = kept("birds-and-bats@20000-40000", there, None, label);
            let none = KeptRecords::default();
            let beside = beside(&first, &none, "birds-and-bats@0-10000");
            assert!(!beside.has_box(&found(new, 2000.0, label)), "{new:?}");
            assert!(beside.has_box(&found(there, 2000.0, label)), "{there:?}");
        }
    }
}
