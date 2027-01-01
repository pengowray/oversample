//! The Call measurements tab's Keep: each call as an annotation with its name
//! and figures, which Regenerate can make again (`crate::kept::measured`).

use super::text;
use crate::dsp::call_shape::{Calls, CallsOfPart, Which, FAINT_DB};
use crate::dsp::pulse_find::PulseBand;
use crate::format_units::khz_range;
use crate::kept::makers::Row;
use crate::kept::measured::{Again, KeptMeasure, Measured, NewSet};
use serde::{Deserialize, Serialize};

/// The settings in a `.batm` file. Hz are of the rate the recording was read
/// at.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    /// Calls were looked for in these frequencies.
    searched_hz: (f32, f32),
    /// Only calls with their peak in these frequencies were kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    peaks_in_hz: Option<(f64, f64)>,
    /// Sounds near the noise were kept too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    with_faint: bool,
}

impl KeptMeasure for CallsOfPart {
    const ID: &'static str = "call-figures-2";
    const TITLE: &'static str = "Call measurements";
    type Saved = Saved;
    type Extra = ();

    async fn extra(_: &Saved, _: &Again, _: &Measured, _: impl Fn(f64)) -> Option<()> {
        Some(())
    }

    fn save(band: &PulseBand, which: &Which, _: &()) -> Saved {
        Saved {
            searched_hz: (band.lo_hz, band.hi_hz),
            peaks_in_hz: which.within,
            with_faint: which.faint,
        }
    }

    fn load(saved: Saved) -> Result<(PulseBand, Which), String> {
        let (lo_hz, hi_hz) = saved.searched_hz;
        let which = Which {
            within: saved.peaks_in_hz,
            faint: saved.with_faint,
        };
        Ok((PulseBand { lo_hz, hi_hz }, which))
    }

    fn rows(saved: &Saved) -> Vec<Row> {
        let range = |(lo, hi): (f64, f64)| khz_range(lo as i64, hi as i64, 1);
        let (lo, hi) = saved.searched_hz;
        let mut rows = vec![("Searched", range((f64::from(lo), f64::from(hi))))];
        if let Some(band) = saved.peaks_in_hz {
            rows.push(("Peak frequency in", range(band)));
        }
        if !saved.with_faint {
            let least = format!("{FAINT_DB:.0}\u{a0}dB over noise, or more");
            rows.push(("Level", least));
        }
        rows
    }

    fn annotate(found: &Calls, _: &(), set: &mut NewSet) {
        let calls = &found.calls;
        if calls.len() > 1 {
            set.group(&format!("{} calls", calls.len()));
        }
        for c in calls {
            let band = (f64::from(c.lo_hz), f64::from(c.hi_hz));
            set.region((c.start_s, c.end_s), Some(band), text::label(c), None);
        }
    }
}
