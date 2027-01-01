//! The bat book species that a recording's calls are compared with.
//!
//! Two bats can call at the same time, so there can be a species for each kind
//! of call: the calls near one frequency. A call is compared with the species
//! that was chosen for the nearest frequency. One bat's calls differ too much
//! for a fixed limit (in the median demo recording, half of the calls are within
//! 0.2 octaves of each other), so with one species all calls are compared with
//! it.

use super::{book, SAME_S};
use crate::dsp::call_shape::groups::steady_hz;
use crate::dsp::call_shape::sequence::counted;
use crate::dsp::call_shape::CallFigures;

/// Calls this near to each other, in octaves, are of one kind. Common and
/// soprano pipistrelles, at 45 and 55 kHz, are 0.29 apart.
const SAME_KIND_OCT: f32 = 0.15;

/// The species chosen for the calls of a recording.
#[derive(Clone, Debug, PartialEq)]
pub struct Compared {
    /// The recording's id. `None`: live sound.
    pub file: Option<u64>,
    kinds: Vec<Kind>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Kind {
    /// The frequency of the call that the species was chosen for.
    hz: f32,
    /// `None`: the user closed the comparison.
    species: Option<&'static str>,
}

fn octaves(a: f32, b: f32) -> f32 {
    (a / b).log2().abs()
}

impl Compared {
    pub fn new(file: Option<u64>) -> Self {
        Self {
            file,
            kinds: Vec::new(),
        }
    }

    fn kind_of(&self, call: &CallFigures) -> Option<usize> {
        let away = |i: usize| octaves(self.kinds[i].hz, steady_hz(call));
        (0..self.kinds.len()).min_by(|&a, &b| away(a).total_cmp(&away(b)))
    }

    /// The species that `call` is compared with. The outer `None`: the user has
    /// not chosen or closed one.
    pub fn species_of(&self, call: &CallFigures) -> Option<Option<&'static str>> {
        Some(self.kinds[self.kind_of(call)?].species)
    }

    /// The user chose `species` for `call`. `label` is the species that the
    /// recording is labelled with and its frequency: calls near that frequency
    /// are still compared with it.
    pub fn choose(
        &mut self,
        call: &CallFigures,
        species: &'static str,
        label: Option<(&'static str, f32)>,
    ) {
        if let Some((species, hz)) = label.filter(|_| self.kinds.is_empty()) {
            let species = Some(species);
            self.kinds.push(Kind { hz, species });
        }
        let new = Kind {
            hz: steady_hz(call),
            species: Some(species),
        };
        match self.kind_of(call) {
            Some(i) if octaves(self.kinds[i].hz, new.hz) < SAME_KIND_OCT => self.kinds[i] = new,
            _ => self.kinds.push(new),
        }
    }

    /// The user closed the comparison of `call`.
    pub fn close(&mut self, call: &CallFigures) {
        match self.kind_of(call) {
            Some(i) => self.kinds[i].species = None,
            None => self.kinds.push(Kind {
                hz: steady_hz(call),
                species: None,
            }),
        }
    }

    /// For each kind of call that has a species, without the kind of the `open`
    /// call: the call in `calls` to draw the typical call over. It is the one
    /// that was open last, else the loudest. `before`: where the calls start that
    /// were open before, the last one first.
    pub fn beside(
        &self,
        open: &CallFigures,
        calls: &[CallFigures],
        before: &[f64],
    ) -> Vec<(usize, &'static str)> {
        let counted = counted(calls);
        let own = self.kind_of(open);
        let call_of = |kind: usize| {
            let is_near = |i: &usize| {
                counted[*i]
                    && book::has_typical(&calls[*i])
                    && self.kind_of(&calls[*i]) == Some(kind)
                    && octaves(self.kinds[kind].hz, steady_hz(&calls[*i])) < SAME_KIND_OCT
            };
            let near: Vec<usize> = (0..calls.len()).filter(is_near).collect();
            let was_open = before.iter().find_map(|t| {
                let is_it = |i: &&usize| (calls[**i].start_s - t).abs() < SAME_S;
                near.iter().find(is_it).copied()
            });
            let level = |i: usize| calls[i].level_db.unwrap_or(f32::MIN);
            was_open.or_else(|| {
                near.into_iter()
                    .max_by(|&a, &b| level(a).total_cmp(&level(b)))
            })
        };
        let kinds = self.kinds.iter().enumerate();
        kinds
            .filter(|(k, _)| Some(*k) != own)
            .filter_map(|(k, kind)| Some((call_of(k)?, kind.species?)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::call_detect::CallKind;
    use crate::dsp::call_shape::{Place, Shape, Sweep};

    fn call(start_s: f64, khz: f32, level_db: f32) -> CallFigures {
        CallFigures {
            start_s,
            end_s: start_s + 0.004,
            kind: Some(CallKind::Bat),
            shape: Shape::Fm,
            peak_hz: khz * 1000.0,
            lo_hz: khz * 900.0,
            hi_hz: khz * 1200.0,
            loudest_at_s: 0.001,
            level_db: Some(level_db),
            over_noise_db: 30.0,
            ends_in_noise: false,
            sweep: Some(Sweep {
                start_hz: khz * 1200.0,
                end_hz: khz * 990.0,
                flattest: Place {
                    at_s: 0.003,
                    hz: khz * 1000.0,
                },
                flattest_rate: -1.0,
                knee: None,
                rate: -5.0,
                harmonic: None,
                harmonics: Vec::new(),
                path: Vec::new(),
            }),
        }
    }

    /// Two bats, near 47 and 32 kHz.
    fn two_bats() -> Vec<CallFigures> {
        vec![
            call(0.10, 47.0, -30.0),
            call(0.12, 32.5, -35.0),
            call(0.20, 49.0, -20.0),
            call(0.22, 31.5, -25.0),
            call(0.30, 48.0, -40.0),
        ]
    }

    #[test]
    fn one_species_is_for_all_calls_until_another_kind_gets_its_own() {
        let calls = two_bats();
        let mut c = Compared::new(None);
        assert_eq!(c.species_of(&calls[0]), None);
        c.choose(&calls[0], "little", None);
        assert!(calls
            .iter()
            .all(|x| c.species_of(x) == Some(Some("little"))));
        assert!(c.beside(&calls[1], &calls, &[]).is_empty());

        c.choose(&calls[1], "gould", None);
        let each: Vec<_> = calls.iter().map(|x| c.species_of(x).unwrap()).collect();
        let (l, g) = (Some("little"), Some("gould"));
        assert_eq!(each, [l, g, l, g, l]);

        // Another choice for a call of the same bat takes the place of the first.
        c.choose(&calls[2], "large", None);
        assert_eq!(c.species_of(&calls[0]), Some(Some("large")));
        assert_eq!(c.species_of(&calls[3]), Some(g));
    }

    #[test]
    fn the_other_bat_keeps_its_typical_call() {
        let calls = two_bats();
        let mut c = Compared::new(None);
        c.choose(&calls[0], "little", None);
        c.choose(&calls[1], "gould", None);
        // The loudest of its kind, until one was open.
        assert_eq!(c.beside(&calls[1], &calls, &[]), [(2, "little")]);
        assert_eq!(c.beside(&calls[4], &calls, &[]), [(3, "gould")]);
        let before = [0.30, 0.22, 0.10];
        assert_eq!(c.beside(&calls[1], &calls, &before), [(4, "little")]);
        // That one is out of view.
        assert_eq!(c.beside(&calls[1], &calls[..4], &before), [(0, "little")]);
        // No call near its frequency.
        let other = [calls[1].clone(), call(0.4, 80.0, -10.0)];
        assert!(c.beside(&calls[1], &other, &[]).is_empty());

        c.close(&calls[0]);
        assert_eq!(c.species_of(&calls[2]), Some(None));
        assert!(c.beside(&calls[1], &calls, &[]).is_empty());
    }

    #[test]
    fn a_label_is_kept_for_the_calls_near_its_frequency() {
        let calls = two_bats();
        let label = Some(("little", 46_000.0));
        let mut c = Compared::new(None);
        c.choose(&calls[1], "gould", label);
        assert_eq!(c.species_of(&calls[0]), Some(Some("little")));
        assert_eq!(c.species_of(&calls[1]), Some(Some("gould")));

        let mut c = Compared::new(None);
        c.choose(&calls[0], "large", label);
        assert!(calls.iter().all(|x| c.species_of(x) == Some(Some("large"))));

        // Closed: for all calls.
        let mut c = Compared::new(None);
        c.close(&calls[0]);
        assert!(calls.iter().all(|x| c.species_of(x) == Some(None)));
    }
}
