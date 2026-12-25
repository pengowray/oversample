//! What Analyse was pressed for on a recording: the whole of it, or parts of
//! it ("Analyse this part"). Birds and bats has one for all of its programs
//! (`CallDetectionState::combined_asked`), and each classifier's results have
//! their own (`ClassifierRun::asked`). An Analyse that was stopped is in it
//! too, so its results are never taken for those of the whole recording.
//!
//! For Birds and bats, the in-built call detector and the noise scan go over a recording from one
//! end to the other, so each part is read on its own, once, as it was asked
//! for ([`Scans::parts`]): a part added later leaves the results of the others
//! as they are. Keep makes one set of the parts that touch ([`Scans::sets`]).

use super::parts::Length;
use super::Method;
use crate::part_of::{part_of, PartOf, Parts, Span};

/// What was asked for on one file and the channels read of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Asked {
    whole: bool,
    parts: Parts,
}

/// What the call detector and the noise scan read of a recording.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scans {
    parts: Vec<PartOf>,
    sets: Vec<PartOf>,
}

impl Asked {
    /// Analyse was pressed for the whole recording.
    pub fn whole(&self) -> bool {
        self.whole
    }

    /// Adds `span` of a recording of `length`, or all of it for `None`, for
    /// an Analyse whose longest windows are those of `method`.
    /// Returns what the models then score: `span` with the parts it touches,
    /// `None` when all was asked for.
    pub fn add(&mut self, span: Option<Span>, length: Length, method: Method) -> Option<Span> {
        let Some(span) = span else {
            self.whole = true;
            return None;
        };
        self.parts.add(span, length.window(method));
        let has = |p: &Span| p.0 <= span.0 && span.1.min(length.total) <= p.1;
        let all = (0, length.total);
        let joined = self.parts.joined(length.total).into_iter();
        Some(joined.map(|p| p.unwrap_or(all)).find(has).unwrap_or(span))
    }

    pub fn is_empty(&self) -> bool {
        !self.whole && self.parts.is_empty()
    }

    /// All that was asked for on a recording of `total` samples: `[None]` for
    /// the whole of it, otherwise the parts, those that touch as one.
    pub fn all(&self, total: u64) -> Vec<PartOf> {
        if self.whole {
            return vec![None];
        }
        self.joined(total)
    }

    /// The parts of a recording of `total` samples, those that touch as one:
    /// `[None]` when they are all of it.
    pub fn joined(&self, total: u64) -> Vec<PartOf> {
        self.parts.joined(total)
    }

    /// The parts of a recording of `total` samples that were asked for, also
    /// those from before all of it was.
    pub fn pieces(&self, total: u64) -> impl Iterator<Item = PartOf> + '_ {
        let pieces = self.parts.pieces().iter();
        pieces.map(move |&p| part_of(p, total))
    }

    /// What to read of a recording of `total` samples. `analysed`: the models
    /// have results for all of it, also without Analyse under Birds and bats.
    pub fn scans(&self, total: u64, analysed: bool) -> Scans {
        let sets = self.parts.joined(total);
        if self.whole || (analysed && sets != [None]) {
            return Scans::of_all();
        }
        Scans {
            parts: self.pieces(total).collect(),
            sets,
        }
    }
}

impl Scans {
    fn of_all() -> Self {
        Scans {
            parts: vec![None],
            sets: vec![None],
        }
    }

    /// The parts, each to be read on its own. None: nothing is wanted.
    pub fn parts(&self) -> &[PartOf] {
        &self.parts
    }

    /// The parts, those that touch as one.
    pub fn sets(&self) -> &[PartOf] {
        &self.sets
    }

    /// The parts are all of the recording.
    pub fn of_whole(&self) -> bool {
        self.sets == [None]
    }

    /// The parts that `set`, one of [`Self::sets`], is made of.
    pub fn parts_of(&self, set: PartOf) -> impl Iterator<Item = PartOf> + '_ {
        let inside = move |p: &PartOf| match (set, *p) {
            (None, _) => true,
            (Some(s), Some(p)) => s.0 <= p.0 && p.1 <= s.1,
            (Some(_), None) => false,
        };
        self.parts.iter().copied().filter(inside)
    }

    /// One of the sets has all of `span`.
    pub fn has(&self, span: Span) -> bool {
        self.sets
            .iter()
            .any(|s| s.is_none_or(|s| s.0 <= span.0 && span.1 <= s.1))
    }

    /// One of the sets has some of `span`.
    pub fn has_some_of(&self, span: Span) -> bool {
        self.sets
            .iter()
            .any(|s| crate::part_of::overlap(*s, Some(span)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: u64 = 1000;
    const LENGTH: Length = Length {
        rate: 1000,
        total: 200 * S,
    };

    const V3: Method = Method::BirdNetV3;

    fn asked(spans: &[(u64, u64)]) -> Asked {
        let mut a = Asked::default();
        for &(from, to) in spans {
            a.add(Some((from * S, to * S)), LENGTH, V3);
        }
        a
    }

    /// Two halves are the whole recording, without a scan of it all.
    #[test]
    fn parts_that_cover_the_recording_are_all_of_it() {
        let a = asked(&[(0, 100), (100, 200)]);
        for analysed in [false, true] {
            let scans = a.scans(LENGTH.total, analysed);
            assert!(scans.of_whole());
            assert_eq!(
                scans.parts(),
                [Some((0, 100 * S)), Some((100 * S, 200 * S))]
            );
            assert_eq!(scans.parts_of(None).count(), 2);
        }
    }

    #[test]
    fn each_part_is_read_on_its_own() {
        let a = asked(&[(10, 20), (50, 60)]);
        let scans = a.scans(LENGTH.total, false);
        assert_eq!(scans.parts(), scans.sets());
        assert!(!scans.of_whole());
        // A third one that touches the first leaves the first as it was.
        let a = asked(&[(10, 20), (50, 60), (15, 30)]);
        let scans = a.scans(LENGTH.total, false);
        let first = Some((10 * S, 20 * S));
        assert!(scans.parts().contains(&first));
        assert_eq!(scans.sets()[0], Some((10 * S, 30 * S)));
        assert_eq!(scans.parts_of(scans.sets()[0]).count(), 2);
        assert!(scans.has((12 * S, 28 * S)) && !scans.has((25 * S, 55 * S)));
        assert!(scans.has_some_of((25 * S, 45 * S)) && !scans.has_some_of((31 * S, 45 * S)));
    }

    /// The gap of half a second is less than a window: it is read too.
    #[test]
    fn the_models_score_the_parts_that_touch() {
        let mut a = asked(&[(10, 20)]);
        let scored = a.add(Some((20 * S + 500, 30 * S)), LENGTH, V3);
        assert_eq!(scored, Some((10 * S, 30 * S)));
        assert_eq!(
            a.add(Some((50 * S, 60 * S)), LENGTH, V3),
            Some((50 * S, 60 * S))
        );
        // Parts that are all of it are scored as parts, so their windows stay.
        assert_eq!(a.add(Some((0, 200 * S)), LENGTH, V3), Some((0, 200 * S)));
        assert_eq!(a.add(None, LENGTH, V3), None);
        assert_eq!(a.scans(LENGTH.total, false).parts(), [None]);
    }

    /// Results of the whole recording from before do not make a part more
    /// than a part of what was asked for.
    #[test]
    fn all_that_was_asked_for() {
        let mut a = asked(&[(10, 20)]);
        assert_eq!(a.all(LENGTH.total), [Some((10 * S, 20 * S))]);
        assert_eq!(a.scans(LENGTH.total, true).sets(), [None]);
        a.add(None, LENGTH, V3);
        assert_eq!(a.all(LENGTH.total), [None]);
        assert!(Asked::default().all(LENGTH.total).is_empty());
    }

    #[test]
    fn results_of_all_of_it_from_the_models_alone_are_enough() {
        let none = Asked::default();
        assert!(none.scans(LENGTH.total, false).parts().is_empty());
        assert_eq!(none.scans(LENGTH.total, true).parts(), [None]);
        assert_eq!(asked(&[(10, 20)]).scans(LENGTH.total, true).parts(), [None]);
    }
}
