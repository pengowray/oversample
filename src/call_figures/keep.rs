//! The Calls tab's Keep: each call as an annotation with its name
//! and figures, which Regenerate can make again (`crate::kept::measured`).

use super::text;
use crate::dsp::call_detect::{CallScanParams, SearchSettings};
use crate::dsp::call_shape::sequence::counted;
use crate::dsp::call_shape::{CallFigures, CallSettings, Calls, CallsOfPart, Which};
use crate::dsp::pulse_find::PulseBand;
use crate::format_units::khz_range;
use crate::kept::makers::{call_rows, Row, TRAIN_ROWS};
use crate::kept::measured::{Again, KeptMeasure, Measured, NewSet};
use serde::{Deserialize, Serialize};

/// The settings in a `.batm` file. Hz are of the rate the recording was read
/// at.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    /// The call detector's. The train settings change nothing here.
    detector: CallScanParams,
    /// Sounds under the detector's band were looked for in these frequencies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    low_hz: Option<(f32, f32)>,
    /// Only calls with their peak in these frequencies were kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    peaks_in_hz: Option<(f64, f64)>,
    /// Sounds that are no bat calls were kept too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    with_others: bool,
}

/// The colour of echoes and of other sounds beside bat calls.
const QUIET: &str = "#999999";

impl KeptMeasure for CallsOfPart {
    const ID: &'static str = "call-figures-6";
    const TITLE: &'static str = "Call measurements";
    const TAB: &'static str = "Calls";
    type Saved = Saved;
    type Extra = ();

    async fn extra(_: &Saved, _: &Again, _: &Measured, _: impl Fn(f64)) -> Option<()> {
        Some(())
    }

    fn save(settings: &CallSettings, which: &Which, _: &()) -> Saved {
        Saved {
            detector: settings.search.params().clone(),
            low_hz: settings.low.map(|b| (b.lo_hz, b.hi_hz)),
            peaks_in_hz: which.within,
            with_others: which.others,
        }
    }

    fn load(saved: Saved) -> Result<(CallSettings, Which), String> {
        let settings = CallSettings {
            search: SearchSettings::new(&saved.detector),
            low: saved
                .low_hz
                .map(|(lo_hz, hi_hz)| PulseBand { lo_hz, hi_hz }),
        };
        let which = Which {
            within: saved.peaks_in_hz,
            others: saved.with_others,
        };
        Ok((settings, which))
    }

    fn rows(saved: &Saved) -> Vec<Row> {
        let range = |(lo, hi): (f64, f64)| khz_range(lo as i64, hi as i64, 1);
        let mut rows = call_rows(&saved.detector);
        rows.retain(|(name, _)| !TRAIN_ROWS.contains(name));
        if let Some(band) = saved.peaks_in_hz {
            rows.push(("Peak frequency in", range(band)));
        }
        if let Some((lo, hi)) = saved.low_hz {
            rows.push(("Lower sounds", range((lo.into(), hi.into()))));
        }
        let others = if saved.with_others { "on" } else { "off" };
        rows.push(("Other sounds", others.to_string()));
        rows
    }

    fn annotate(found: &Calls, _: &(), set: &mut NewSet) {
        let calls = &found.calls;
        if calls.len() > 1 {
            set.group(&group_label(calls));
        }
        let counted = counted(calls);
        for (c, counts) in calls.iter().zip(counted) {
            let band = (f64::from(c.lo_hz), f64::from(c.hi_hz));
            let colour = (!counts).then_some(QUIET);
            set.region((c.start_s, c.end_s), Some(band), text::label(c), colour);
        }
    }
}

/// "5 calls, 2 echoes, 1 other sound"
fn group_label(calls: &[CallFigures]) -> String {
    let count = |is: fn(&CallFigures) -> bool, one: &str, more: &str| {
        let n = calls.iter().filter(|c| is(c)).count();
        (n > 0).then(|| format!("{n} {}", if n == 1 { one } else { more }))
    };
    let has_bats = calls.iter().any(CallFigures::is_bat_call);
    let others = match has_bats {
        true => ("other sound", "other sounds"),
        false => ("sound", "sounds"),
    };
    let all = [
        count(CallFigures::is_bat_call, "call", "calls"),
        count(CallFigures::is_echo, "echo", "echoes"),
        count(CallFigures::is_other, others.0, others.1),
    ];
    all.into_iter().flatten().collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::call_detect::CallKind;
    use crate::dsp::call_shape::Shape;

    #[test]
    fn the_settings_in_a_file_give_the_same_search() {
        let params = CallScanParams {
            threshold_db: 9.0,
            band_hi_hz: Some(60_000.0),
            ..Default::default()
        };
        let seen = PulseBand {
            lo_hz: 300.0,
            hi_hz: 96_000.0,
        };
        let settings = CallSettings::new(SearchSettings::new(&params), seen, 192_000);
        assert!(settings.low.is_some());
        let which = Which {
            within: Some((30e3, 50e3)),
            others: true,
        };
        let saved = CallsOfPart::save(&settings, &which, &());
        let text = yaml_serde::to_string(&saved).unwrap();
        let back: Saved = yaml_serde::from_str(&text).unwrap();
        assert_eq!(CallsOfPart::load(back), Ok((settings, which)));
        let rows = CallsOfPart::rows(&saved);
        assert!(rows.contains(&("Other sounds", "on".to_string())));
        assert!(rows.iter().all(|(name, _)| !name.contains("rain")));
    }

    #[test]
    fn a_group_says_how_many_are_calls() {
        let of = |kind| CallFigures {
            kind,
            start_s: 0.0,
            end_s: 0.005,
            shape: Shape::Unclear,
            peak_hz: 40e3,
            lo_hz: 35e3,
            hi_hz: 45e3,
            loudest_at_s: 0.0,
            level_db: None,
            over_noise_db: 20.0,
            ends_in_noise: false,
            sweep: None,
            quiet: false,
        };
        let (bat, echo) = (of(Some(CallKind::Bat)), of(Some(CallKind::Echo)));
        let low = of(None);
        let all = [bat.clone(), bat, echo, low.clone()];
        assert_eq!(group_label(&all), "2 calls, 1 echo, 1 other sound");
        assert_eq!(group_label(&[low.clone(), low]), "2 sounds");
    }
}
