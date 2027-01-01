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
use crate::dsp::call_shape::sequence::{Phase, Sequence};
use crate::dsp::call_shape::CallFigures;

/// Calls this near to each other, in octaves, are of one kind. Common and
/// soprano pipistrelles, at 45 and 55 kHz, are 0.29 apart.
const SAME_KIND_OCT: f32 = 0.25;

/// The species chosen for the calls of a recording.
#[derive(Clone, Debug, PartialEq)]
pub struct Compared {
    /// The recording's id. `None`: live sound.
    pub file: Option<u64>,
    /// The sample rate that the frequencies of the calls are for.
    rate: u32,
    kinds: Vec<Kind>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Kind {
    /// The frequency of the call that the species was chosen for.
    hz: f32,
    /// `hz` is the bat book's, for the species that the recording is labelled
    /// with.
    from_book: bool,
    /// `None`: the user closed the comparison.
    species: Option<&'static str>,
}

/// The species that a recording is labelled with.
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub species: &'static str,
    /// Of each of its typical calls in the book.
    pub hz: Vec<f32>,
}

fn octaves(a: f32, b: f32) -> f32 {
    (a / b).log2().abs()
}

impl Compared {
    pub fn new(file: Option<u64>, rate: u32) -> Self {
        Self {
            file,
            rate,
            kinds: Vec::new(),
        }
    }

    /// The same choices after the recording's sample rate was corrected to
    /// `rate`.
    pub fn at_rate(mut self, rate: u32) -> Self {
        if self.rate != rate {
            let times = rate as f32 / self.rate as f32;
            for kind in self.kinds.iter_mut().filter(|k| !k.from_book) {
                kind.hz *= times;
            }
            self.rate = rate;
        }
        self
    }

    fn nearest(&self, hz: f32) -> Option<usize> {
        let away = |i: usize| octaves(self.kinds[i].hz, hz);
        (0..self.kinds.len()).min_by(|&a, &b| away(a).total_cmp(&away(b)))
    }

    fn kind_of(&self, call: &CallFigures) -> Option<usize> {
        self.nearest(steady_hz(call))
    }

    /// Whether `call` is compared with the same choice as a call at `hz`.
    pub fn is_same_kind(&self, hz: f32, call: &CallFigures) -> bool {
        self.nearest(hz) == self.kind_of(call)
    }

    /// The species that `call` is compared with. The outer `None`: the user has
    /// not chosen or closed one.
    pub fn species_of(&self, call: &CallFigures) -> Option<Option<&'static str>> {
        Some(self.kinds[self.kind_of(call)?].species)
    }

    /// The choice for the calls near `hz`.
    fn set(&mut self, hz: f32, species: Option<&'static str>) {
        let new = Kind {
            hz,
            from_book: false,
            species,
        };
        match self.nearest(hz) {
            Some(i) if octaves(self.kinds[i].hz, hz) < SAME_KIND_OCT => self.kinds[i] = new,
            _ => self.kinds.push(new),
        }
    }

    /// The calls near the frequencies of the label's species are still compared
    /// with it when another call gets a species of its own.
    fn keep_label(&mut self, label: Option<&Label>) {
        let Some(label) = label else { return };
        for &hz in &label.hz {
            let has = |k: &Kind| octaves(k.hz, hz) < SAME_KIND_OCT;
            if !self.kinds.iter().any(has) {
                self.kinds.push(Kind {
                    hz,
                    from_book: true,
                    species: Some(label.species),
                });
            }
        }
    }

    /// The user chose `species` for `call`.
    pub fn choose(&mut self, call: &CallFigures, species: &'static str, label: Option<&Label>) {
        if self.kinds.iter().all(|k| k.species.is_none()) {
            // A label stays closed where the user closed it. Otherwise this is
            // the only species again, and for all calls.
            self.keep_label(label);
            self.kinds.retain(|k| k.species.is_some());
        }
        self.set(steady_hz(call), Some(species));
    }

    /// The user closed the comparison of `call`.
    pub fn close(&mut self, call: &CallFigures, label: Option<&Label>) {
        if self.kinds.is_empty() {
            self.keep_label(label);
        }
        self.set(steady_hz(call), None);
    }

    /// The species of the other kinds of call than `open`, each with its
    /// frequency. The label's species only when one of `calls` is near the
    /// frequency that the book gives for it: its calls can be far from that.
    pub fn others(&self, open: &CallFigures, calls: &[CallFigures]) -> Vec<(f32, &'static str)> {
        let own = self.species_of(open).flatten();
        let mut all: Vec<(f32, &'static str)> = Vec::new();
        for kind in &self.kinds {
            let Some(species) = kind.species.filter(|s| Some(*s) != own) else {
                continue;
            };
            let is_near = |c: &CallFigures| octaves(kind.hz, steady_hz(c)) < SAME_KIND_OCT;
            if kind.from_book && !calls.iter().any(is_near) {
                continue;
            }
            if all.iter().all(|(_, s)| *s != species) {
                all.push((kind.hz, species));
            }
        }
        all
    }

    /// The calls that were compared with `species` are compared with the nearest
    /// other choice.
    pub fn remove(&mut self, species: &'static str) {
        self.kinds.retain(|k| k.species != Some(species));
    }

    /// For each species, without the one over the `open` call: the call in
    /// `calls` to draw the typical call over. It is the one that was open last,
    /// else the loudest near the frequency of the choice. `before`: where the
    /// calls start that were open before, the last one first.
    pub fn beside(
        &self,
        open: &CallFigures,
        calls: &[CallFigures],
        before: &[f64],
    ) -> Vec<(usize, &'static str)> {
        let over_open = Some(open).filter(|c| book::has_typical(c));
        let own = over_open.and_then(|c| self.species_of(c)).flatten();
        if self
            .kinds
            .iter()
            .all(|k| k.species.is_none_or(|s| Some(s) == own))
        {
            return Vec::new();
        }
        let row = Sequence::of(calls);
        let call_of = |kind: usize| {
            let is_of = |i: &usize| {
                let c = &calls[*i];
                row.counted[*i] && book::has_typical(c) && self.kind_of(c) == Some(kind)
            };
            let all: Vec<usize> = (0..calls.len()).filter(is_of).collect();
            let was_open = before.iter().find_map(|t| {
                let is_it = |i: &&usize| (calls[**i].start_s - t).abs() < SAME_S;
                all.iter().find(is_it).copied()
            });
            // The calls of a feeding buzz fall to the frequencies of other bats.
            let is_near = |i: &usize| {
                row.phases[*i] != Some(Phase::Buzz)
                    && octaves(self.kinds[kind].hz, steady_hz(&calls[*i])) < SAME_KIND_OCT
            };
            let level = |i: usize| calls[i].level_db.unwrap_or(f32::MIN);
            was_open.or_else(|| {
                let near = all.iter().copied().filter(is_near);
                near.max_by(|&a, &b| level(a).total_cmp(&level(b)))
            })
        };
        let mut out: Vec<(usize, &'static str)> = Vec::new();
        for (k, kind) in self.kinds.iter().enumerate() {
            let Some(species) = kind.species.filter(|s| Some(*s) != own) else {
                continue;
            };
            if out.iter().all(|(_, s)| *s != species) {
                out.extend(call_of(k).map(|i| (i, species)));
            }
        }
        out
    }
}

/// Calls of one kind have their peaks within this of each other, as a share.
const SAME_PEAK: f32 = 0.08;

/// The call to compare with the bat book, of the places `among` in `calls`: the
/// loudest of the main kind. That is the peak frequency with the most sound
/// near it, in ms of calls, without calls whose ends noise hides if there are
/// others. The loudest of all is often a different sound: of 85 kHz calls of a
/// horseshoe bat with a 17 kHz one among them, it was that one. With this, the
/// right species was among the first 5 of its region for 65% of the test
/// recordings, and with the loudest for 61% (`research/call-figures/rank.py`).
pub fn clearest(calls: &[CallFigures], among: Vec<usize>) -> Option<usize> {
    let sweeps = |i: &usize| calls[*i].sweep.is_some();
    let whole = |i: &usize| sweeps(i) && !calls[*i].ends_in_noise;
    let only = |keep: &dyn Fn(&usize) -> bool| {
        let some: Vec<usize> = among.iter().copied().filter(|i| keep(i)).collect();
        (!some.is_empty()).then_some(some)
    };
    let mut kept = only(&whole).or_else(|| only(&sweeps)).unwrap_or(among);
    let peak = |i: usize| calls[i].peak_hz;
    let level = |i: usize| calls[i].level_db.unwrap_or(f32::MIN);
    let loudest = |of: &[usize]| {
        let all = of.iter().copied();
        all.max_by(|&a, &b| level(a).total_cmp(&level(b)))
    };
    if kept.len() < 3 {
        return loudest(&kept);
    }
    kept.sort_by(|&a, &b| peak(a).total_cmp(&peak(b)));
    // For each call, those near it are a part of the sorted list.
    let (mut from, mut to, mut ms) = (0, 0, 0.0);
    let mut main = (0.0, 0..0);
    for &i in &kept {
        while to < kept.len() && peak(kept[to]) <= peak(i) * (1.0 + SAME_PEAK) {
            ms += calls[kept[to]].length_ms();
            to += 1;
        }
        while peak(kept[from]) * (1.0 + SAME_PEAK) < peak(i) {
            ms -= calls[kept[from]].length_ms();
            from += 1;
        }
        if ms > main.0 {
            main = (ms, from..to);
        }
    }
    loudest(&kept[main.1])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_call_to_compare_is_of_the_main_kind() {
        let all = |calls: &[CallFigures]| clearest(calls, (0..calls.len()).collect());
        let bat = [(0.1, 85.0, -40.0), (0.2, 84.0, -35.0), (0.3, 86.0, -45.0)];
        let mut calls: Vec<_> = bat.iter().map(|&(t, khz, db)| call(t, khz, db)).collect();
        assert_eq!(all(&calls), Some(1));
        // A louder sound at another frequency.
        calls.push(call(0.4, 17.0, -10.0));
        assert_eq!(all(&calls), Some(1));
        // One long call counts for more than several short ones.
        calls.push(call(0.5, 50.0, -50.0));
        calls[4].end_s = calls[4].start_s + 0.040;
        assert_eq!(all(&calls), Some(4));
        calls[4].end_s = calls[4].start_s + 0.004;
        // A call whose ends noise hides, only when there is no other.
        calls[1].ends_in_noise = true;
        assert_eq!(all(&calls[..3]), Some(0));
        assert_eq!(all(&calls[1..2]), Some(0));
        // Of two calls, the louder.
        assert_eq!(all(&calls[2..4]), Some(1));
        assert_eq!(all(&[]), None);
    }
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
            quiet: false,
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

    const L: Option<&str> = Some("little");
    const G: Option<&str> = Some("gould");

    fn none_chosen() -> Compared {
        Compared::new(None, 192_000)
    }

    fn each(c: &Compared, calls: &[CallFigures]) -> Vec<Option<&'static str>> {
        calls.iter().map(|x| c.species_of(x).unwrap()).collect()
    }

    fn label(khz: &[f32]) -> Label {
        Label {
            species: "little",
            hz: khz.iter().map(|k| k * 1000.0).collect(),
        }
    }

    #[test]
    fn one_species_is_for_all_calls_until_another_kind_gets_its_own() {
        let calls = two_bats();
        let mut c = none_chosen();
        assert_eq!(c.species_of(&calls[0]), None);
        c.choose(&calls[0], "little", None);
        assert_eq!(each(&c, &calls), [L; 5]);
        assert!(c.beside(&calls[1], &calls, &[]).is_empty());
        assert!(c.others(&calls[1], &calls).is_empty());

        c.choose(&calls[1], "gould", None);
        assert_eq!(each(&c, &calls), [L, G, L, G, L]);
        assert_eq!(c.others(&calls[1], &calls), [(47_000.0, "little")]);

        // Another choice for a call of the same bat takes the place of the first.
        c.choose(&call(0.5, 53.0, -20.0), "large", None);
        assert_eq!(c.species_of(&calls[0]), Some(Some("large")));
        assert_eq!(c.species_of(&calls[3]), Some(G));

        c.remove("large");
        assert_eq!(each(&c, &calls), [G; 5]);
    }

    #[test]
    fn a_label_is_another_bat_only_with_calls_near_its_frequency() {
        let label = Label {
            species: "labelled",
            hz: vec![47_000.0],
        };
        let calls = [call(0.1, 37.0, -20.0), call(0.2, 36.0, -20.0)];
        let mut c = Compared::new(None, 250_000);
        c.choose(&calls[0], "chosen", Some(&label));
        assert!(c.others(&calls[0], &calls).is_empty());
        let both = [calls[0].clone(), call(0.3, 46.0, -20.0)];
        assert_eq!(c.others(&calls[0], &both), [(47_000.0, "labelled")]);
    }

    #[test]
    fn the_other_bat_keeps_its_typical_call() {
        let calls = two_bats();
        let mut c = none_chosen();
        c.choose(&calls[0], "little", None);
        c.choose(&calls[1], "gould", None);
        // The loudest of its kind, until one was open.
        assert_eq!(c.beside(&calls[1], &calls, &[]), [(2, "little")]);
        assert_eq!(c.beside(&calls[4], &calls, &[]), [(3, "gould")]);
        let before = [0.30, 0.22, 0.10];
        assert_eq!(c.beside(&calls[1], &calls, &before), [(4, "little")]);
        // That one is out of view.
        assert_eq!(c.beside(&calls[1], &calls[..4], &before), [(0, "little")]);
        // A call far from its frequency only if it was open.
        let other = [calls[1].clone(), call(0.4, 80.0, -10.0)];
        assert!(c.beside(&calls[1], &other, &[]).is_empty());
        assert_eq!(c.beside(&calls[1], &other, &[0.4]), [(1, "little")]);

        // No typical call is drawn over a sound without a path.
        let mut click = call(0.6, 47.0, -20.0);
        click.sweep = None;
        let drawn = c.beside(&click, &calls, &[]);
        assert_eq!(drawn, [(2, "little"), (3, "gould")]);

        // One species for both kinds is drawn once.
        c.choose(&calls[1], "little", None);
        assert!(c.beside(&calls[1], &calls, &[]).is_empty());
    }

    #[test]
    fn closing_is_for_one_kind_of_call() {
        let calls = two_bats();
        let mut c = none_chosen();
        c.choose(&calls[0], "little", None);
        c.close(&calls[1], None);
        assert_eq!(each(&c, &calls), [L, None, L, None, L]);
        c.choose(&calls[1], "gould", None);
        assert_eq!(each(&c, &calls), [L, G, L, G, L]);
        c.close(&calls[0], None);
        assert_eq!(each(&c, &calls), [None, G, None, G, None]);
        assert!(c.beside(&calls[1], &calls, &[]).is_empty());
        // The only species again.
        c.close(&calls[1], None);
        c.choose(&calls[1], "gould", None);
        assert_eq!(each(&c, &calls), [G; 5]);
    }

    #[test]
    fn a_label_is_kept_for_the_calls_near_its_frequencies() {
        let calls = two_bats();
        let of_46 = label(&[46.0]);
        let mut c = none_chosen();
        c.choose(&calls[1], "gould", Some(&of_46));
        assert_eq!(each(&c, &calls), [L, G, L, G, L]);

        let mut c = none_chosen();
        c.choose(&calls[0], "large", Some(&of_46));
        assert_eq!(each(&c, &calls), [Some("large"); 5]);

        // Closed first for the other bat.
        let mut c = none_chosen();
        c.close(&calls[1], Some(&of_46));
        assert_eq!(each(&c, &calls), [L, None, L, None, L]);
        c.choose(&calls[1], "gould", Some(&of_46));
        assert_eq!(each(&c, &calls), [L, G, L, G, L]);

        // Closed for its own calls, it doesn't come back.
        let mut c = none_chosen();
        c.close(&calls[0], Some(&of_46));
        assert_eq!(each(&c, &calls), [None; 5]);
        c.choose(&calls[1], "gould", Some(&of_46));
        assert_eq!(each(&c, &calls), [G; 5]);

        // A species with two typical calls, one of them like the other bat's.
        let mut c = none_chosen();
        c.choose(&calls[1], "gould", Some(&label(&[35.0, 46.0])));
        assert_eq!(each(&c, &calls), [L, G, L, G, L]);
    }

    #[test]
    fn a_corrected_rate_keeps_the_choices() {
        let calls = two_bats();
        let mut c = none_chosen();
        c.choose(&calls[0], "little", None);
        c.choose(&calls[1], "gould", None);
        let c = c.at_rate(1_920_000);
        let fast: Vec<CallFigures> = [470.0, 325.0].map(|k| call(0.1, k, -30.0)).into();
        assert_eq!(each(&c, &fast), [L, G]);
    }
}
