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
//! One Keep of two parts a few seconds apart leaves out nothing, although a
//! window of one can end in the other. Regenerate does the same with what its
//! set has: [`Beside::sets_of_kept`].

use super::{record, same_sound, ChannelsRead, GeneratedEntry, KeptRecords};
use crate::annotations::{Annotation, AnnotationKind};
use crate::classifier::combined::FoundBox;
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

/// The annotations of the sets next to new ones.
#[derive(Default)]
pub struct Beside {
    areas: Vec<Area>,
    /// Those of the set itself, when it is made again.
    own: Vec<Area>,
}

impl Beside {
    /// Those of file `file` beside the sets `ids`, which are of one program
    /// with [`super::one_set_per_sound`] and of the channels `read`. Reactive.
    pub fn sets(state: AppState, file: u64, ids: &[String], read: &ChannelsRead) -> Self {
        state.annotations.store().with(|s| {
            s.get(file)
                .map(|set| Self::among(&set.annotations, &set.generated, ids, read))
                .unwrap_or_default()
        })
    }

    /// Those of file `file` beside the kept set `id`, which is made again.
    /// What the set has stays in it, also when another set has it. Reactive.
    pub fn sets_of_kept(state: AppState, file: u64, id: &str, read: &ChannelsRead) -> Self {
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
        read: &ChannelsRead,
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
        read: &ChannelsRead,
    ) -> Self {
        // Nothing is beside the whole recording.
        let programs: Vec<_> = ids.iter().map(|id| part_of::split_id(id)).collect();
        if programs.iter().any(|(_, part)| part.is_none()) {
            return Self::default();
        }
        // A set whose record does not say which channels it is of counts.
        let other_channels = |id: &str| match generated.record_for(id, annotations) {
            Some(GeneratedEntry::Record(r)) => r.channels_read().is_some_and(|c| c != *read),
            _ => false,
        };
        let beside = |id: &str| {
            let (program, _) = part_of::split_id(id);
            programs.iter().any(|(p, _)| *p == program)
                && !ids.iter().any(|new| same_sound(new, id))
                && !other_channels(id)
        };
        let mut seen: HashMap<String, bool> = HashMap::new();
        let mut is_beside = |a: &Annotation| {
            record::auto_value(a).is_some_and(|id| match seen.get(&id) {
                Some(is) => *is,
                None => {
                    let is = beside(&id);
                    seen.insert(id, is);
                    is
                }
            })
        };
        let areas = annotations.iter().filter(|a| is_beside(a));
        Self {
            areas: areas.filter_map(area).collect(),
            own: Vec::new(),
        }
    }

    /// One of them is at `time` (seconds), and the set itself had nothing
    /// there: for windows, of which there is one at a time.
    pub fn has_time(&self, time: f64) -> bool {
        self.has(|a| a.time.0 <= time && time < a.time.1)
    }

    /// One of them is the box `b`, and the set itself did not have it: the same
    /// name, and at least half of the smaller one's time and frequencies in
    /// both. The part that a set is of can change where a box over its edge
    /// starts or ends.
    pub fn has_box(&self, b: &FoundBox) -> bool {
        let half = |a: (f64, f64), b: (f64, f64)| {
            let shared = a.1.min(b.1) - a.0.max(b.0);
            shared > 0.0 && shared * 2.0 >= (a.1 - a.0).min(b.1 - b.0)
        };
        self.has(|a| {
            half(a.time, (b.t0, b.t1))
                && a.freq.is_none_or(|f| half(f, (b.f0, b.f1)))
                && a.label.as_deref().map(name) == Some(name(&b.label))
        })
    }

    fn has(&self, is: impl Fn(&Area) -> bool) -> bool {
        self.areas.iter().any(&is) && !self.own.iter().any(&is)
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

    /// What is beside the set `id` of channel 6, with only `first` kept.
    fn beside(first: &Annotation, generated: &KeptRecords, id: &str) -> Beside {
        let ids = [id.to_string()];
        Beside::among(std::slice::from_ref(first), generated, &ids, &channel(6))
    }

    /// At 1000 samples a second: 0 to 10 s was kept, with the window from 9
    /// to 12 s.
    #[test]
    fn the_window_over_an_edge_is_in_the_set_that_was_first() {
        let first = kept("birdnet@0-10000", (9.0, 12.0), None, "Song thrush 0.91");
        let beside = |id: &str| beside(&first, &KeptRecords::default(), id);
        let next = beside("birdnet@10000-20000");
        assert!(next.has_time(10.5) && !next.has_time(12.0) && !next.has_time(13.5));
        for other in [
            // Its own set, and those that a Keep takes out.
            "birdnet@0-10000",
            "birdnet@5000-20000",
            "birdnet",
            // Another program.
            "birdnet-v3@10000-20000",
        ] {
            assert!(!beside(other).has_time(10.5), "{other}");
        }
    }

    /// At 1000 samples a second: 0 to 10 s and 13 to 20 s were kept at once,
    /// with the windows from 9 to 12 s and from 11 to 14 s.
    #[test]
    fn a_set_made_again_has_what_it_had() {
        let annotations = [
            kept("birdnet@0-10000", (9.0, 12.0), None, "Song thrush 0.91"),
            kept("birdnet@13000-20000", (11.0, 14.0), None, "Wren 0.72"),
        ];
        let none = KeptRecords::default();
        let again = |id: &str| Beside::among_kept(&annotations, &none, id, &channel(6));
        assert!(!again("birdnet@0-10000").has_time(11.5));
        assert!(!again("birdnet@13000-20000").has_time(11.5));
        // What only the other one has is still left out.
        assert!(again("birdnet@0-10000").has_time(13.0));
        // The same for boxes.
        let robin = |id: &str| kept(id, (10.5, 12.5), None, "European Robin 0.60");
        let annotations = [robin("birdnet@0-10000"), robin("birdnet@13000-20000")];
        let found = FoundBox {
            t0: 10.5,
            t1: 12.5,
            f0: 2000.0,
            f1: 6000.0,
            label: "European Robin 0.60".into(),
            scientific: None,
            class: BoxClass::Animal,
        };
        let again = |set: &[Annotation]| {
            Beside::among_kept(set, &none, "birdnet@0-10000", &channel(6)).has_box(&found)
        };
        assert!(!again(&annotations) && again(&annotations[1..]));
    }

    /// The set that was first is of channel 5 or of channel 6.
    #[test]
    fn a_set_of_other_channels_is_not_beside() {
        let first = kept("birdnet@0-10000", (9.0, 12.0), None, "Song thrush 0.91");
        for number in [5, 6] {
            let mut generated = KeptRecords::default();
            generated.put(super::super::KeptRecord::new(
                ("birdnet", Some((0, 10_000))),
                &first.created_at,
                1000,
                &channel(number),
                Default::default(),
                Default::default(),
            ));
            let next = beside(&first, &generated, "birdnet@10000-20000");
            assert_eq!(next.has_time(10.5), number == 6, "channel {number}");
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
        let found = |t0: f64, t1: f64, f0: f64, label: &str| {
            beside.has_box(&FoundBox {
                t0,
                t1,
                f0,
                f1: f0 + 4000.0,
                label: label.into(),
                scientific: None,
                class: BoxClass::Animal,
            })
        };
        // The score can be another one, and the box a little shorter.
        assert!(found(9.5, 11.0, 2100.0, "European Robin 0.72"));
        assert!(!found(9.5, 11.0, 2100.0, "Wren 0.72"));
        assert!(!found(10.8, 13.0, 2100.0, "European Robin 0.72"));
        assert!(!found(9.5, 11.0, 5500.0, "European Robin 0.72"));
    }
}
