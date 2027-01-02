//! A call beside the typical calls of the bat book: which species have
//! figures like it, and the species' typical call laid over it.
//!
//! This is a shortlist. Many species have the same figures, and one species
//! changes its call with the space around it. In a test on 266 species
//! without a region, the right one was among the 20 nearest for about half of
//! the recordings (`research/call-figures`). So nothing here names a species
//! as the answer.

use crate::bat_book::call_sketch::{self, shape_at, CallSketch, Range, SketchCall};
use crate::bat_book::data::get_manifest;
use crate::bat_book::types::{BatBookRegion, Commonness};
use crate::dsp::call_shape::CallFigures;

/// A figure that the bat book has a range for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Figure {
    Length,
    Peak,
    Start,
    Characteristic,
    End,
}

impl Figure {
    pub const ALL: [Figure; 5] = [
        Figure::Length,
        Figure::Peak,
        Figure::Start,
        Figure::Characteristic,
        Figure::End,
    ];

    /// Of a call, in ms or kHz. A very quiet call has no start and end: any sweep
    /// there is hidden by noise.
    pub fn of(self, c: &CallFigures) -> Option<f64> {
        let khz = |hz: f32| f64::from(hz) / 1000.0;
        let sweep = c.sweep.as_ref();
        let ends = sweep.filter(|_| !c.quiet);
        match self {
            Self::Length => Some(c.length_ms()),
            Self::Peak => Some(khz(c.peak_hz)),
            Self::Start => ends.map(|s| khz(s.start_hz)),
            Self::Characteristic => sweep.map(|s| khz(s.flattest.hz)),
            Self::End => ends.map(|s| khz(s.end_hz)),
        }
    }

    /// The figure's name in the bat book's files.
    pub fn field(self) -> &'static str {
        match self {
            Self::Length => "duration_ms",
            Self::Peak => "peak_khz",
            Self::Start => "start_khz",
            Self::Characteristic => "characteristic_khz",
            Self::End => "end_khz",
        }
    }

    /// Of a species' typical call, in ms or kHz.
    pub fn range(self, c: &SketchCall) -> Option<&Range> {
        match self {
            Self::Length => c.duration_ms.as_ref(),
            Self::Peak => c.peak_khz.as_ref(),
            Self::Start => c.start_khz.as_ref(),
            Self::Characteristic => c.characteristic_khz.as_ref(),
            Self::End => c.end_khz.as_ref(),
        }
    }

    /// Whether the figure of `call` is in the range of the species' call. `None`
    /// when the book has no number.
    fn fits(self, call: &CallFigures, typical: &SketchCall) -> Option<bool> {
        let (fits, _) = self.compare(self.of(call)?, self.range(typical)?)?;
        Some(fits)
    }

    /// The range, or when the book has none, the end of the line drawn for the
    /// species. Few sources give the start and the end, so without this the
    /// species from those sources have too few figures to be compared.
    fn range_or_drawn(self, c: &SketchCall) -> Option<Range> {
        let point = match self {
            Self::Start => c.shape.first(),
            Self::End => c.shape.last(),
            _ => None,
        };
        let drawn = || {
            point.map(|p| Range {
                min: None,
                typical: Some(p[1]),
                max: None,
            })
        };
        self.range(c).cloned().or_else(drawn)
    }

    /// Noise hides the quiet ends of a call: it is longer, and a sweep down
    /// starts higher, than what was measured. Then a lower value than the
    /// species' typical one says nothing against the species.
    fn is_cut_off(self, call: &CallFigures, range: &Range) -> bool {
        let hides = match self {
            Self::Length => true,
            Self::Start => call.sweep.as_ref().is_some_and(|s| s.rate < 0.0),
            _ => false,
        };
        let lower = || Some(self.of(call)? < range.value()?);
        call.ends_in_noise && hides && lower() == Some(true)
    }

    /// The range around a typical value without one, as a share. Lengths differ
    /// more: distance and noise hide a call's quiet ends.
    fn around(self) -> f64 {
        match self {
            Self::Length => 0.4,
            _ => 0.1,
        }
    }

    /// Whether `value` is in the range, and how far from it, 0 or more. `None`
    /// when the book has no number.
    fn compare(self, value: f64, range: &Range) -> Option<(bool, f64)> {
        let typical = range.value()?;
        let (lo, hi) = match (range.min, range.max) {
            (Some(a), Some(b)) => (a, b),
            _ => (
                typical * (1.0 - self.around()),
                typical * (1.0 + self.around()),
            ),
        };
        if value <= 0.0 || typical <= 0.0 || lo <= 0.0 {
            return None;
        }
        let outside = (lo / value).ln().max((value / hi).ln()).max(0.0);
        let from_typical = (value / typical).ln().abs();
        let unit = self.around();
        // As the two are written, with one decimal.
        let fits = value >= lo - 0.05 && value <= hi + 0.05;
        Some((fits, (outside + from_typical * 0.2) / unit))
    }
}

/// The least figures of a species that have to be in the book.
const ENOUGH: usize = 3;
/// The largest `Fit::away` of a similar call.
const CLOSE: f64 = 1.5;
/// Added to `Fit::away` for the order, for each step from "very common" to
/// "vagrant". Small: it decides between species that fit about equally well. The
/// test recordings can't show what it is worth, because they have about as many
/// of rare species as of common ones. It did not make their results worse.
const RARER: f64 = 0.2;

/// The typical calls in the book are of bats. Lower sounds are not compared.
const LOWEST_BAT_HZ: f32 = 8_000.0;

/// Whether `call` can be compared with the book.
pub fn has_typical(call: &CallFigures) -> bool {
    call.sweep.is_some() && call.peak_hz >= LOWEST_BAT_HZ
}

/// A species that calls are compared with.
#[derive(Clone, Copy, Debug)]
pub struct Candidate {
    pub species: &'static CallSketch,
    /// In the region. `None`: the book doesn't say.
    pub commonness: Option<Commonness>,
}

impl Candidate {
    fn rarity(self) -> f64 {
        let steps = match self.commonness {
            Some(Commonness::VeryCommon) => 0.0,
            Some(Commonness::Common) => 1.0,
            None => 1.5,
            Some(Commonness::Uncommon) => 2.0,
            Some(Commonness::Rare | Commonness::Endangered) => 3.0,
            Some(Commonness::Vagrant) => 4.0,
        };
        steps * RARER
    }
}

/// How a call compares with a species.
#[derive(Clone, Debug, PartialEq)]
pub struct Fit {
    pub species: &'static CallSketch,
    /// The one of its search calls that is the most like it.
    pub call: &'static SketchCall,
    /// How many figures could be compared.
    known: usize,
    /// Mean distance from the species' ranges. 0: like its typical call.
    away: f64,
    /// Of the figures that the book has a number for, how many are in the
    /// species' range, and how many there are. Those that noise hides, or that
    /// were not found, are not counted.
    pub in_range: (usize, usize),
    /// In the region. `None`: the book doesn't say.
    pub commonness: Option<Commonness>,
}

impl Fit {
    pub fn name(&self) -> &'static str {
        species_name(self.species)
    }

    /// Its calls stay at one frequency, with a short sweep before and after: those
    /// of horseshoe, leaf-nosed, mustached and bulldog bats.
    pub fn is_constant(&self) -> bool {
        is_constant(self.species)
    }

    /// Where a figure of `call` is. `None` when the book has no number.
    pub fn of(&self, figure: Figure, call: &CallFigures) -> Option<Against> {
        against(self.species, self.call, figure, call)
    }

    /// The typical call, laid over `call`. Its name in the picture says when
    /// the species is the one that the recording's metadata names.
    pub fn place(&self, call: &CallFigures, in_metadata: bool) -> Option<Placed> {
        let name = self.name();
        let name = if in_metadata {
            format!("{name} (metadata)")
        } else {
            name.to_string()
        };
        place(call, name, self.call)
    }

    /// Enough figures to compare, and not far from the ranges. In the test
    /// recordings the right species was this close about half of the time.
    pub fn is_close(&self) -> bool {
        self.known >= ENOUGH && self.away <= CLOSE
    }
}

/// The species' name in the bat book. The sketches have names of their own,
/// some of them different.
pub fn species_name(s: &'static CallSketch) -> &'static str {
    let in_book = crate::bat_book::data::species(&s.id).map(|b| b.name.as_str());
    in_book
        .or(s.common_name.as_deref())
        .unwrap_or(&s.scientific_name)
}

/// Where a typical call is flattest, in kHz. The peak of a steep call can be far
/// over it, so that is used only when the book has no drawn line.
fn flattest_khz(c: &SketchCall) -> Option<f64> {
    let drawn = || {
        // As in `dsp::call_shape`: the flattest eighth of the second half.
        let part = 1.0 / 8.0;
        let khz = |share: f64| shape_at(&c.shape, share);
        let rate = |from: f64| (khz(from + part) / khz(from)).ln().abs();
        let each = (0..=24).map(|i| 0.5 + f64::from(i) / 64.0);
        let from = each.min_by(|a, b| rate(*a).total_cmp(&rate(*b)))?;
        (c.shape.len() > 1).then(|| khz(from + part / 2.0))
    };
    let known = |r: &Option<Range>| r.as_ref().and_then(Range::value);
    let khz = known(&c.characteristic_khz).or_else(drawn);
    khz.or_else(|| known(&c.peak_khz)).filter(|k| *k > 0.0)
}

/// The frequencies of a species' typical calls, in Hz.
pub fn typical_hz(species: &CallSketch) -> Vec<f32> {
    let each = species.calls.iter().filter_map(flattest_khz);
    each.map(|khz| (khz * 1000.0) as f32).collect()
}

/// Where a figure of a call is against the species' range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Against {
    In,
    Outside,
    /// Noise hides the ends of the call, so that its value is higher than what
    /// was measured.
    Higher,
    /// The closing sweep of a call at a constant frequency is often too quiet to
    /// be found. What was measured as the end is the constant frequency then.
    NotFound,
}

/// A call that ends this near to its constant frequency has no closing sweep.
/// Nearly all in the book end lower.
const CLOSING_SWEEP: f32 = 0.97;

pub(crate) fn is_constant(species: &CallSketch) -> bool {
    matches!(species.call_type.as_str(), "CF-FM" | "CF")
}

/// The ranking does not use this: without the ends that were not found, or
/// without the start, the right species of the 27 test recordings of such bats
/// was not among the first 5 more often (`research/call-figures/rank.py`).
fn against(
    species: &CallSketch,
    typical: &SketchCall,
    figure: Figure,
    call: &CallFigures,
) -> Option<Against> {
    let fits = figure.fits(call, typical)?;
    let has_no_end = || {
        let sweep = call.sweep.as_ref();
        sweep.is_some_and(|s| s.end_hz > s.flattest.hz * CLOSING_SWEEP)
    };
    let is_higher = || {
        figure
            .range(typical)
            .is_some_and(|r| figure.is_cut_off(call, r))
    };
    Some(match fits {
        true => Against::In,
        false if is_higher() => Against::Higher,
        false if figure == Figure::End && is_constant(species) && has_no_end() => Against::NotFound,
        false => Against::Outside,
    })
}

/// `call` against one species. `None` when the book has no figures for it.
pub fn fit(call: &CallFigures, species: &'static CallSketch) -> Option<Fit> {
    species
        .calls
        .iter()
        .filter_map(|typical| {
            let (mut known, mut away) = (0, 0.0);
            for f in Figure::ALL {
                let Some((value, range)) = f.of(call).zip(f.range_or_drawn(typical)) else {
                    continue;
                };
                if let Some((_, d)) = f.compare(value, &range) {
                    known += 1;
                    away += if f.is_cut_off(call, &range) { 0.0 } else { d };
                }
            }
            let places = Figure::ALL.map(|f| against(species, typical, f, call));
            let count = |p: Against| places.iter().filter(|q| **q == Some(p)).count();
            (known > 0).then(|| Fit {
                species,
                call: typical,
                known,
                away: away / known as f64,
                in_range: (
                    count(Against::In),
                    count(Against::In) + count(Against::Outside),
                ),
                commonness: None,
            })
        })
        .min_by(|a, b| a.away.total_cmp(&b.away))
}

/// The species of the region with typical calls in the book. All of them for
/// the Global book, which lists families.
pub fn species_of(region: BatBookRegion) -> Vec<Candidate> {
    let listed: Vec<_> = get_manifest(region)
        .entries
        .iter()
        .filter_map(|e| {
            Some(Candidate {
                species: call_sketch::for_species(e.id)?,
                commonness: e.commonness,
            })
        })
        .collect();
    if region == BatBookRegion::Global || listed.is_empty() {
        let all = call_sketch::all().iter();
        return all
            .map(|species| Candidate {
                species,
                commonness: None,
            })
            .collect();
    }
    listed
}

/// `call` against each of `species`, the most similar first, and of two that are
/// about equally similar the more common one. Sorted by the distance and not by
/// how many figures are in the species' ranges: that found the right species less
/// often (`research/call-figures`).
pub fn ranked(call: &CallFigures, species: &[Candidate]) -> Vec<Fit> {
    let each = species.iter();
    let mut all: Vec<(f64, Fit)> = each
        .filter_map(|c| {
            let f = fit(call, c.species)?;
            let commonness = c.commonness;
            Some((f.away + c.rarity(), Fit { commonness, ..f }))
        })
        .collect();
    // Few known figures say little, however well they fit.
    let enough = |f: &Fit| f.known >= ENOUGH;
    all.sort_by(|(x, a), (y, b)| {
        enough(b)
            .cmp(&enough(a))
            .then(x.total_cmp(y))
            .then_with(|| a.name().cmp(b.name()))
    });
    all.into_iter().map(|(_, f)| f).collect()
}

/// A species' typical call, placed in time over a recorded one.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub name: String,
    /// Seconds in the recording, and Hz.
    pub line: Vec<(f64, f64)>,
}

const LINE_POINTS: usize = 48;

/// Lays `typical` over `call` where the two lines are nearest to each other.
/// Its length and frequencies stay as they are in the book.
fn place(call: &CallFigures, name: String, typical: &SketchCall) -> Option<Placed> {
    let length = typical.duration_ms.as_ref()?.value()? / 1000.0;
    if typical.shape.len() < 2 || length <= 0.0 {
        return None;
    }
    let hz = |share: f64| shape_at(&typical.shape, share) * 1000.0;
    let path = &call.sweep.as_ref()?.path;
    let own = call.end_s - call.start_s;
    // Mean distance of the two lines where both are, when it starts `shift`
    // after the call.
    let distance = |shift: f64| {
        let (mut sum, mut n) = (0.0, 0usize);
        for p in path {
            let share = (f64::from(p.at_s) - shift) / length;
            if (0.0..=1.0).contains(&share) {
                sum += (f64::from(p.hz) / hz(share)).ln().abs();
                n += 1;
            }
        }
        // Most of the shorter one has to be beside the longer one.
        let share = n as f64 / path.len() as f64;
        (share >= 0.7 * (length / own).min(1.0) && n > 0).then(|| sum / n as f64)
    };
    let (first, last) = (-length, own);
    let shift = (0..=80)
        .map(|i| first + (last - first) * f64::from(i) / 80.0)
        .chain([0.0])
        .filter_map(|s| distance(s).map(|d| (s, d)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(0.0, |(s, _)| s);
    let line = (0..LINE_POINTS)
        .map(|i| {
            let share = i as f64 / (LINE_POINTS - 1) as f64;
            (call.start_s + shift + share * length, hz(share))
        })
        .collect();
    Some(Placed { name, line })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::call_shape::{PathPoint, Place, Shape, Sweep};

    /// The typical search call of `id`, as if recorded.
    fn recorded(id: &str) -> CallFigures {
        let s = call_sketch::for_species(id).unwrap();
        let c = &s.calls[0];
        let ms = c.duration_ms.as_ref().unwrap().value().unwrap();
        let at = |share: f64| (shape_at(&c.shape, share) * 1000.0) as f32;
        let hz = |r: &Option<Range>, or: f32| {
            r.as_ref()
                .and_then(Range::value)
                .map_or(or, |k| (k * 1000.0) as f32)
        };
        let path = (0..60).map(|i| {
            let share = i as f64 / 59.0;
            PathPoint {
                at_s: (share * ms / 1000.0) as f32,
                hz: at(share),
                db: 0.0,
            }
        });
        CallFigures {
            start_s: 1.0,
            end_s: 1.0 + ms / 1000.0,
            kind: None,
            shape: Shape::FmQcf,
            peak_hz: hz(&c.peak_khz, at(0.7)),
            lo_hz: at(1.0),
            hi_hz: at(0.0),
            loudest_at_s: 0.0,
            level_db: Some(-20.0),
            over_noise_db: 40.0,
            ends_in_noise: false,
            quiet: false,
            sweep: Some(Sweep {
                start_hz: hz(&c.start_khz, at(0.0)),
                end_hz: hz(&c.end_khz, at(1.0)),
                flattest: Place {
                    at_s: 0.0,
                    hz: hz(&c.characteristic_khz, at(0.8)),
                },
                flattest_rate: 0.0,
                knee: None,
                rate: -5.0,
                harmonic: None,
                harmonics: Vec::new(),
                path: path.collect(),
            }),
        }
    }

    #[test]
    fn a_typical_call_fits_its_own_species() {
        let id = "pipistrellus_pipistrellus";
        let call = recorded(id);
        let fit = fit(&call, call_sketch::for_species(id).unwrap()).unwrap();
        for f in Figure::ALL {
            let fits = f.fits(&call, fit.call);
            assert_ne!(fits, Some(false), "{f:?}");
        }
        assert!(fit.is_close());
        let ranked = ranked(&call, &species_of(BatBookRegion::Europe));
        let place = ranked.iter().position(|f| f.species.id == id).unwrap();
        assert!(place < 3, "{place}");
        // A horseshoe bat's call is nothing like it.
        let far = ranked
            .iter()
            .find(|f| f.species.id == "rhinolophus_hipposideros");
        assert!(!far.unwrap().is_close());
    }

    #[test]
    fn a_horseshoe_call_without_its_closing_sweep_has_no_end_to_compare() {
        let id = "rhinolophus_ferrumequinum";
        let species = call_sketch::for_species(id).unwrap();
        let mut call = recorded(id);
        let whole = fit(&call, species).unwrap();
        assert!(whole.is_constant());
        assert_eq!(whole.of(Figure::End, &call), Some(Against::In));
        let sweep = call.sweep.as_mut().unwrap();
        sweep.end_hz = sweep.flattest.hz;
        let cut = fit(&call, species).unwrap();
        assert_eq!(cut.of(Figure::End, &call), Some(Against::NotFound));
        assert_eq!(cut.in_range.1 + 1, whole.in_range.1);
        // Another bat's call ends where it ends.
        let other = call_sketch::for_species("pipistrellus_pipistrellus").unwrap();
        let other = fit(&call, other).unwrap();
        assert_eq!(other.of(Figure::End, &call), Some(Against::Outside));
    }

    /// A quiet call of Gould's wattled bat from Melbourne, whose ends noise
    /// hides. It was after all species with more figures in the book while this
    /// one had only 2, the length and the characteristic frequency.
    #[test]
    fn a_species_with_few_figures_in_the_book_can_be_first() {
        let id = "chalinolobus_gouldii";
        let mut call = recorded(id);
        call.end_s = call.start_s + 0.004;
        call.peak_hz = 31_000.0;
        call.ends_in_noise = true;
        let sweep = call.sweep.as_mut().unwrap();
        (sweep.start_hz, sweep.end_hz) = (38_700.0, 30_400.0);
        sweep.flattest.hz = 30_800.0;
        let species = species_of(BatBookRegion::VicAustralia);
        assert_eq!(ranked(&call, &species)[0].species.id, id);

        // The length says nothing against it, unless the whole call was seen.
        let typical = fit(&call, call_sketch::for_species(id).unwrap()).unwrap();
        assert_eq!(typical.of(Figure::Length, &call), Some(Against::Higher));
        call.ends_in_noise = false;
        assert_eq!(typical.of(Figure::Length, &call), Some(Against::Outside));
    }

    /// Which of two species is first for the typical call of `a`.
    fn first_of(a: (&str, Commonness), b: (&str, Commonness)) -> &'static str {
        let all = [a, b].map(|(id, commonness)| Candidate {
            species: call_sketch::for_species(id).unwrap(),
            commonness: Some(commonness),
        });
        ranked(&recorded(a.0), &all)[0].species.id.as_str()
    }

    #[test]
    fn the_more_common_of_two_similar_species_is_first() {
        let (common, rare) = (Commonness::VeryCommon, Commonness::Vagrant);
        let (a, b) = ("vespadelus_vulturnus", "vespadelus_regulus");
        assert_eq!(first_of((a, common), (b, rare)), a);
        assert_eq!(first_of((a, rare), (b, common)), b);
        // The calls of these start at 41 and 66 kHz.
        let (a, b) = ("chalinolobus_gouldii", "scotorepens_balstoni");
        assert_eq!(first_of((a, rare), (b, common)), a);
    }

    #[test]
    fn a_typical_call_lies_on_the_same_call() {
        let id = "pipistrellus_pipistrellus";
        let call = recorded(id);
        let s = call_sketch::for_species(id).unwrap();
        let placed = place(&call, String::new(), &s.calls[0]).unwrap();
        assert!((placed.line[0].0 - call.start_s).abs() < 1e-4);
        assert!((placed.line[LINE_POINTS - 1].0 - call.end_s).abs() < 1e-4);
    }

    #[test]
    fn every_typical_call_with_figures_has_a_frequency() {
        let of = |id: &str| typical_hz(call_sketch::for_species(id).unwrap());
        // Its typical calls have no peak or characteristic frequency.
        let hz = of("myotis_macropus");
        assert!(
            hz.iter().all(|h| (30_000.0..50_000.0).contains(h)),
            "{hz:?}"
        );
        // The book has its peak at 37 kHz, and its line is flattest near 31 kHz.
        let hz = of("myotis_myotis")[0];
        assert!((28_000.0..34_000.0).contains(&hz), "{hz}");
        for s in call_sketch::all() {
            let figures = s.calls.iter().any(|c| c.shape.len() > 1);
            assert!(!figures || !typical_hz(s).is_empty(), "{}", s.id);
        }
    }

    #[test]
    fn every_region_has_species_to_compare_with() {
        for region in BatBookRegion::ALL {
            assert!(!species_of(*region).is_empty(), "{region:?}");
        }
    }
}
