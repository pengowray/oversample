//! What the sets next to a new one already have.
//!
//! A classifier's windows and the bird boxes reach over the edges of a part.
//! Two parts that touch and are analysed one after the other are one set
//! (`crate::part_of::Parts`), but a part that is kept next to a set from
//! before (the file was closed in between, or the set came from Google Drive)
//! has the window over their edge a second time. Keep and Regenerate leave
//! out of a set what a neighbouring set of the same program has.

use super::{record, same_sound};
use crate::annotations::{Annotation, AnnotationKind};
use crate::classifier::combined::FoundBox;
use crate::part_of;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;

struct Area {
    time: (f64, f64),
    /// `None`: all frequencies.
    freq: Option<(f64, f64)>,
    label: Option<String>,
}

/// The annotations of the sets next to new ones.
#[derive(Default)]
pub struct Beside(Vec<Area>);

impl Beside {
    /// Those of file `file` beside the sets `ids`, which are of one program
    /// with [`super::one_set_per_sound`]. Reactive.
    pub fn sets(state: AppState, file: u64, ids: &[String]) -> Self {
        state.annotations.store().with(|s| {
            s.get(file)
                .map(|set| Self::among(&set.annotations, ids))
                .unwrap_or_default()
        })
    }

    fn among(annotations: &[Annotation], ids: &[String]) -> Self {
        // Nothing is beside the whole recording.
        let programs: Vec<_> = ids.iter().map(|id| part_of::split_id(id)).collect();
        if programs.iter().any(|(_, part)| part.is_none()) {
            return Self::default();
        }
        let beside = |id: &str| {
            let (program, _) = part_of::split_id(id);
            programs.iter().any(|(p, _)| *p == program)
                && !ids.iter().any(|new| same_sound(new, id))
        };
        let area = |a: &Annotation| match &a.kind {
            AnnotationKind::Region(r) => Some(Area {
                time: (r.time_start, r.time_end),
                freq: r.freq_low.zip(r.freq_high),
                label: r.label.clone(),
            }),
            _ => None,
        };
        Beside(
            annotations
                .iter()
                .filter(|a| record::auto_value(a).is_some_and(|id| beside(&id)))
                .filter_map(area)
                .collect(),
        )
    }

    /// One of them is at `time` (seconds): for windows, of which there is one
    /// at a time.
    pub fn has_time(&self, time: f64) -> bool {
        self.0.iter().any(|a| a.time.0 <= time && time < a.time.1)
    }

    /// One of them is the box `b`: the same name, and at least half of the
    /// smaller one's time and frequencies in both. The part that a set is of
    /// can change where a box over its edge starts or ends.
    pub fn has_box(&self, b: &FoundBox) -> bool {
        let half = |a: (f64, f64), b: (f64, f64)| {
            let shared = a.1.min(b.1) - a.0.max(b.0);
            shared > 0.0 && shared * 2.0 >= (a.1 - a.0).min(b.1 - b.0)
        };
        self.0.iter().any(|a| {
            half(a.time, (b.t0, b.t1))
                && a.freq.is_none_or(|f| half(f, (b.f0, b.f1)))
                && a.label.as_deref().map(name) == Some(name(&b.label))
        })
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

    /// At 1000 samples a second: 0 to 10 s was kept, with the window from 9
    /// to 12 s.
    #[test]
    fn the_window_over_an_edge_is_in_the_set_that_was_first() {
        let first = kept("birdnet@0-10000", (9.0, 12.0), None, "Song thrush 0.91");
        let beside = |id: &str| Beside::among(std::slice::from_ref(&first), &[id.to_string()]);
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

    #[test]
    fn a_box_over_an_edge_is_known_by_its_name_and_place() {
        let first = kept(
            "birds-and-bats@0-10000",
            (9.0, 11.0),
            Some((2000.0, 6000.0)),
            "European Robin 0.60",
        );
        let ids = ["birds-and-bats@10000-20000".to_string()];
        let beside = Beside::among(std::slice::from_ref(&first), &ids);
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
