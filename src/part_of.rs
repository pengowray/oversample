//! Samples of a recording that something was done for: what an Analyse
//! scored, a kept set is of, and Regenerate reads.
//!
//! A part is `None` for the whole recording. [`part_of`] is the only place
//! that decides that, so the parts 0 to 100 s and 100 to 200 s of a recording
//! of 200 s are the whole recording for everything that asks.

use std::borrow::Cow;

/// The first sample, and the one after the last.
pub type Span = (u64, u64);

/// `None`: the whole recording.
pub type PartOf = Option<Span>;

/// `span` of a recording of `total` samples: `None` when it is all of it.
pub fn part_of((start, end): Span, total: u64) -> PartOf {
    let (start, end) = (start.min(total), end.min(total));
    (start > 0 || end < total).then_some((start, end))
}

/// True when the two parts share a sample.
pub fn overlap(a: PartOf, b: PartOf) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.0 < b.1 && b.0 < a.1,
        _ => true,
    }
}

/// The samples that are in both parts, and `None` when there are none.
pub fn in_both(a: PartOf, b: PartOf) -> Option<PartOf> {
    match (a, b) {
        (Some(a), Some(b)) => overlap(Some(a), Some(b)).then(|| Some((a.0.max(b.0), a.1.min(b.1)))),
        (a, b) => Some(a.or(b)),
    }
}

/// `span` in seconds, at sample rate `rate`.
pub fn secs((start, end): Span, rate: u32) -> (f64, f64) {
    let rate = f64::from(rate.max(1));
    (start as f64 / rate, end as f64 / rate)
}

/// How the programs of BattyBirdNET start (`battybirdnet-uk`), and how they
/// do in the id of a part (`battybirdnet_uk@480000-1113600`). The versions
/// before sets of parts take every id that starts with the first for a set of
/// the whole recording, and their Regenerate would make it one.
const BATS: &str = "battybirdnet-";
const BATS_OF_PART: &str = "battybirdnet_";

/// The `auto` value of `program`'s set for `part`: `birdnet@480000-1113600`,
/// or the program alone for the whole recording.
pub fn set_id(program: &str, part: PartOf) -> String {
    let Some((start, end)) = part else {
        return program.to_string();
    };
    match program.strip_prefix(BATS) {
        Some(region) => format!("{BATS_OF_PART}{region}@{start}-{end}"),
        None => format!("{program}@{start}-{end}"),
    }
}

/// The program and the part in an `auto` value ([`set_id`]). A text after
/// `@` that is not a part belongs to the program's name.
pub fn split_id(id: &str) -> (Cow<'_, str>, PartOf) {
    let parsed = id.rsplit_once('@').and_then(|(program, part)| {
        let (start, end) = part.split_once('-')?;
        Some((program, (start.parse().ok()?, end.parse().ok()?)))
    });
    let Some((program, part)) = parsed else {
        return (id.into(), None);
    };
    let program = match program.strip_prefix(BATS_OF_PART) {
        Some(region) => format!("{BATS}{region}").into(),
        None => program.into(),
    };
    (program, Some(part))
}

/// The order of two sets by their `auto` values: by program, then the whole
/// recording, then its parts from the first one. As text,
/// `birdnet@1056000-1536000` would come before `birdnet@96000-576000`.
pub fn id_order(a: &str, b: &str) -> std::cmp::Ordering {
    split_id(a).cmp(&split_id(b))
}

/// The parts of a recording that something was asked for, in time order. None
/// overlap: only what is not there yet is added. A piece never changes once
/// it is in, so what was found in it can be kept under it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parts(Vec<Span>);

impl Parts {
    /// Adds `span`, without what is there already. Closer than `reach`
    /// samples to a part that is there, it also takes the samples between
    /// them. With `reach` the length of a classifier's window, no window is in
    /// two parts that do not touch, and none is added by taking them.
    pub fn add(&mut self, (mut start, mut end): Span, reach: u64) {
        if start >= end {
            return;
        }
        for &(a, b) in &self.0 {
            if b <= start && start - b < reach {
                start = b;
            }
            if end <= a && a - end < reach {
                end = a;
            }
        }
        let mut at = start;
        let mut new = Vec::new();
        for &(a, b) in self.0.iter().filter(|p| p.0 < end && p.1 > start) {
            if at < a {
                new.push((at, a));
            }
            at = at.max(b);
        }
        if at < end {
            new.push((at, end));
        }
        self.0.extend(new);
        self.0.sort_unstable();
    }

    /// The parts as they were added.
    pub fn pieces(&self) -> &[Span] {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The parts, with those that touch as one, in a recording of `total`
    /// samples: `[None]` when they are all of it.
    pub fn joined(&self, total: u64) -> Vec<PartOf> {
        let mut out: Vec<Span> = Vec::new();
        for &(a, b) in &self.0 {
            match out.last_mut() {
                Some(last) if last.1 >= a => last.1 = last.1.max(b),
                _ => out.push((a, b)),
            }
        }
        out.into_iter()
            .filter(|p| p.0 < total)
            .map(|p| part_of(p, total))
            .collect()
    }

    /// True when all of `part` of a recording of `total` samples is in them.
    pub fn has(&self, part: PartOf, total: u64) -> bool {
        let (start, end) = part.unwrap_or((0, total));
        self.joined(total).iter().any(|p| match p {
            None => true,
            Some((a, b)) => *a <= start && end <= *b,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: u64 = 48_000;

    fn parts(asked: &[Span], reach: u64) -> Parts {
        let mut p = Parts::default();
        for &(a, b) in asked {
            p.add((a * S, b * S), reach);
        }
        p
    }

    #[test]
    fn all_of_the_recording_is_no_part() {
        assert_eq!(part_of((0, 100), 100), None);
        assert_eq!(part_of((0, 900), 100), None);
        assert_eq!(part_of((0, 99), 100), Some((0, 99)));
        assert_eq!(part_of((1, 100), 100), Some((1, 100)));
        // Two halves.
        let p = parts(&[(0, 100), (100, 200)], 3 * S);
        assert_eq!(p.pieces().len(), 2);
        assert_eq!(p.joined(200 * S), [None]);
        assert!(p.has(None, 200 * S));
        assert!(!p.has(None, 201 * S));
        assert_eq!(set_id("birdnet", p.joined(200 * S)[0]), "birdnet");
    }

    #[test]
    fn what_two_parts_share() {
        let (a, b) = (Some((10, 20)), Some((15, 40)));
        assert_eq!(in_both(a, b), Some(Some((15, 20))));
        assert_eq!(in_both(a, Some((20, 40))), None);
        assert_eq!(in_both(a, None), Some(a));
        assert_eq!(in_both(None, None), Some(None));
    }

    #[test]
    fn ids_have_the_part() {
        for (id, program, part) in [
            ("birdnet", "birdnet", None),
            ("birdnet@5-80", "birdnet", Some((5, 80))),
            ("battybirdnet_uk@0-9", "battybirdnet-uk", Some((0, 9))),
            ("birdnet@home", "birdnet@home", None),
            ("birdnet@5-", "birdnet@5-", None),
        ] {
            assert_eq!(split_id(id), (program.into(), part));
            assert_eq!(set_id(program, part), id);
        }
    }

    #[test]
    fn sets_are_in_the_order_of_their_parts() {
        let in_order = [
            "battybirdnet-uk",
            "battybirdnet_uk@0-9",
            "birdnet",
            "birdnet@96000-576000",
            "birdnet@1056000-1536000",
            "birdnet-v3@0-9",
        ];
        let mut ids = in_order;
        ids.sort_unstable();
        assert_ne!(ids, in_order);
        ids.sort_unstable_by(|a, b| id_order(a, b));
        assert_eq!(ids, in_order);
    }

    #[test]
    fn only_what_is_missing_is_added() {
        let p = parts(&[(15, 20), (10, 30)], 0);
        assert_eq!(
            p.pieces(),
            [(10 * S, 15 * S), (15 * S, 20 * S), (20 * S, 30 * S)]
        );
        assert_eq!(p.joined(60 * S), [Some((10 * S, 30 * S))]);
        let inside = parts(&[(10, 30), (15, 20)], 0);
        assert_eq!(inside.pieces(), [(10 * S, 30 * S)]);
        let partly = parts(&[(10, 20), (15, 30)], 0);
        assert_eq!(partly.pieces(), [(10 * S, 20 * S), (20 * S, 30 * S)]);
        assert!(partly.has(Some((12 * S, 28 * S)), 60 * S));
        assert!(!partly.has(Some((5 * S, 28 * S)), 60 * S));
    }

    /// Parts closer than a window: the window from 18 to 21 s is in both of
    /// 10 to 20 s and 20.5 to 30 s.
    #[test]
    fn parts_closer_than_a_window_become_one() {
        let half = S / 2;
        for asked in [
            [(10 * S, 20 * S), (20 * S + half, 30 * S)],
            [(20 * S + half, 30 * S), (10 * S, 20 * S)],
        ] {
            let mut p = Parts::default();
            for a in asked {
                p.add(a, 3 * S);
            }
            assert_eq!(p.joined(60 * S), [Some((10 * S, 30 * S))]);
        }
        // A window fits between these.
        let apart = parts(&[(10, 20), (23, 30)], 3 * S);
        assert_eq!(apart.joined(60 * S).len(), 2);
        // Between two parts, both gaps are closed.
        let three = parts(&[(0, 10), (20, 30), (12, 18)], 3 * S);
        assert_eq!(three.joined(30 * S), [None]);
    }

    #[test]
    fn whole_overlaps_everything() {
        assert!(overlap(None, Some((5, 6))) && overlap(Some((5, 6)), None));
        assert!(overlap(Some((5, 7)), Some((6, 9))));
        assert!(!overlap(Some((5, 7)), Some((7, 9))));
    }
}
