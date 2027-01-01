//! A call beside the typical calls of the bat book: which species have
//! figures like it, and the species' typical call laid over it.
//!
//! This is a shortlist. Many species have the same figures, and one species
//! changes its call with the space around it. In a test on 266 species
//! without a region, the right one was among the 20 nearest for less than half of
//! the recordings (`research/call-figures`). So nothing here names a species
//! as the answer.

use crate::bat_book::call_sketch::{self, shape_at, CallSketch, Range, SketchCall};
use crate::bat_book::data::get_manifest;
use crate::bat_book::types::BatBookRegion;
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

    /// Of a call, in ms or kHz.
    pub fn of(self, c: &CallFigures) -> Option<f64> {
        let khz = |hz: f32| f64::from(hz) / 1000.0;
        let sweep = c.sweep.as_ref();
        match self {
            Self::Length => Some(c.length_ms()),
            Self::Peak => Some(khz(c.peak_hz)),
            Self::Start => sweep.map(|s| khz(s.start_hz)),
            Self::Characteristic => sweep.map(|s| khz(s.flattest.hz)),
            Self::End => sweep.map(|s| khz(s.end_hz)),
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

    /// Whether `value` is in the range of the species' call. `None` when the
    /// book has no number.
    pub fn fits(self, value: f64, typical: &SketchCall) -> Option<bool> {
        Some(self.compare(value, self.range(typical)?)?.0)
    }

    /// How far outside a range still counts as in it, as a share. Lengths
    /// differ more: distance and noise hide a call's quiet ends.
    fn slack(self) -> f64 {
        match self {
            Self::Length => 0.15,
            _ => 0.03,
        }
    }

    /// The same around a typical value without a range.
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
        let fits = outside <= self.slack();
        Some((fits, (outside + from_typical * 0.2) / unit))
    }
}

/// The least figures of a species that have to be in the book.
const ENOUGH: usize = 3;
/// The largest `Fit::away` of a similar call.
const CLOSE: f64 = 1.5;

/// How a call compares with a species.
#[derive(Clone, Debug, PartialEq)]
pub struct Fit {
    pub species: &'static CallSketch,
    /// The one of its search calls that is the most like it.
    pub call: &'static SketchCall,
    /// How many of the figures the book has.
    known: usize,
    /// Mean distance from the species' ranges. 0: like its typical call.
    away: f64,
}

impl Fit {
    pub fn name(&self) -> &'static str {
        species_name(self.species)
    }

    /// Enough figures to compare, and not far from the ranges. In the test
    /// recordings the right species was this close about half of the time.
    pub fn is_close(&self) -> bool {
        self.known >= ENOUGH && self.away <= CLOSE
    }
}

pub fn species_name(s: &'static CallSketch) -> &'static str {
    s.common_name.as_deref().unwrap_or(&s.scientific_name)
}

/// `call` against one species. `None` when the book has no figures for it.
pub fn fit(call: &CallFigures, species: &'static CallSketch) -> Option<Fit> {
    species
        .calls
        .iter()
        .filter_map(|typical| {
            let (mut known, mut away) = (0, 0.0);
            for f in Figure::ALL {
                let compared = f
                    .of(call)
                    .zip(f.range(typical))
                    .and_then(|(v, r)| f.compare(v, r));
                if let Some((_, d)) = compared {
                    known += 1;
                    away += d;
                }
            }
            (known > 0).then(|| Fit {
                species,
                call: typical,
                known,
                away: away / known as f64,
            })
        })
        .min_by(|a, b| a.away.total_cmp(&b.away))
}

/// The species of the region with typical calls in the book. All of them for
/// the Global book, which lists families.
pub fn species_of(region: BatBookRegion) -> Vec<&'static CallSketch> {
    let listed: Vec<_> = get_manifest(region)
        .entries
        .iter()
        .filter_map(|e| call_sketch::for_species(e.id))
        .collect();
    if region == BatBookRegion::Global || listed.is_empty() {
        return call_sketch::all().iter().collect();
    }
    listed
}

/// `call` against each of `species`, the most similar first. Sorted by the
/// distance and not by how many figures are in the species' ranges: that found
/// the right species less often (`research/call-figures`).
pub fn ranked(call: &CallFigures, species: &[&'static CallSketch]) -> Vec<Fit> {
    let mut all: Vec<Fit> = species.iter().filter_map(|s| fit(call, s)).collect();
    // Few known figures say little, however well they fit.
    let enough = |f: &Fit| f.known >= ENOUGH;
    all.sort_by(|a, b| {
        enough(b)
            .cmp(&enough(a))
            .then(a.away.total_cmp(&b.away))
            .then_with(|| a.name().cmp(b.name()))
    });
    all
}

/// A species' typical call, placed in time over a recorded one.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub name: &'static str,
    /// Seconds in the recording, and Hz.
    pub line: Vec<(f64, f64)>,
}

const LINE_POINTS: usize = 48;

/// Lays `typical` over `call` where the two lines are nearest to each other.
/// Its length and frequencies stay as they are in the book.
pub fn place(call: &CallFigures, name: &'static str, typical: &SketchCall) -> Option<Placed> {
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
            let fits = f.of(&call).and_then(|v| f.fits(v, fit.call));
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
    fn a_typical_call_lies_on_the_same_call() {
        let id = "pipistrellus_pipistrellus";
        let call = recorded(id);
        let s = call_sketch::for_species(id).unwrap();
        let placed = place(&call, "", &s.calls[0]).unwrap();
        assert!((placed.line[0].0 - call.start_s).abs() < 1e-4);
        assert!((placed.line[LINE_POINTS - 1].0 - call.end_s).abs() < 1e-4);
    }

    #[test]
    fn every_region_has_species_to_compare_with() {
        for region in BatBookRegion::ALL {
            assert!(!species_of(*region).is_empty(), "{region:?}");
        }
    }
}
