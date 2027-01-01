//! The table of calls as a CSV file.

use crate::call_annotations::kind_label;
use crate::dsp::call_shape::sequence::{Phase, Sequence, Spread};
use crate::dsp::call_shape::CallFigures;

/// Units are in the names, so that a spreadsheet or script needs no other
/// text. Hz and seconds are as the recording is read. `group_khz` is the median
/// peak of the call's group, and empty when the calls make one group.
const COLUMNS: &str = "file,call,start_s,end_s,length_ms,kind,name,peak_khz,start_khz,knee_khz,\
characteristic_khz,end_khz,lowest_khz,highest_khz,sweep_rate_khz_per_ms,\
characteristic_rate_khz_per_ms,knee_at_ms,characteristic_at_ms,group_khz,interval_ms,part_of,\
measured_harmonic,other_harmonics_db,level_dbfs,over_noise_db,ends_hidden_by_noise";

/// `calls` are in time order. `file`: the recording's name.
pub fn table(file: &str, calls: &[CallFigures]) -> String {
    let mut out = String::from(COLUMNS);
    out.push_str("\r\n");
    let row = Sequence::of(calls);
    let group_khz: Vec<Option<f64>> = (0..row.groups.count)
        .map(|g| {
            let own = calls.iter().zip(&row.groups.of);
            let own = own.filter(|(_, of)| **of == Some(g));
            let peaks = Spread::of(own.map(|(c, _)| f64::from(c.peak_hz) / 1000.0));
            peaks.filter(|_| row.groups.count > 1).map(|s| s.median)
        })
        .collect();
    for (i, c) in calls.iter().enumerate() {
        let khz = |hz: f32| format!("{:.2}", hz / 1000.0);
        let or_none = |v: Option<String>| v.unwrap_or_default();
        let s = c.sweep.as_ref();
        // Noise hides any sweep at the ends of a very quiet call.
        let ends = s.filter(|_| !c.quiet);
        let harmonics = s.map(|s| {
            let each = s
                .harmonics
                .iter()
                .map(|h| format!("{}:{:.0}", h.number, h.db));
            each.collect::<Vec<_>>().join(" ")
        });
        let cells = [
            quoted(file),
            (i + 1).to_string(),
            format!("{:.5}", c.start_s),
            format!("{:.5}", c.end_s),
            format!("{:.3}", c.length_ms()),
            c.kind.map_or("", kind_label).to_string(),
            super::text::shape_name(c.shape).to_string(),
            khz(c.peak_hz),
            or_none(ends.map(|s| khz(s.start_hz))),
            or_none(s.and_then(|s| s.knee).map(|k| khz(k.hz))),
            or_none(s.map(|s| khz(s.flattest.hz))),
            or_none(ends.map(|s| khz(s.end_hz))),
            khz(c.lo_hz),
            khz(c.hi_hz),
            or_none(ends.map(|s| rate(s.rate))),
            or_none(s.map(|s| rate(s.flattest_rate))),
            or_none(
                s.and_then(|s| s.knee)
                    .map(|k| format!("{:.3}", k.at_s * 1000.0)),
            ),
            or_none(s.map(|s| format!("{:.3}", s.flattest.at_s * 1000.0))),
            or_none(
                row.groups.of[i]
                    .and_then(|g| group_khz[g])
                    .map(|khz| format!("{khz:.2}")),
            ),
            or_none(row.intervals[i].map(|g| format!("{:.2}", g * 1000.0))),
            match row.phases[i] {
                Some(Phase::Approach) => "approach",
                Some(Phase::Buzz) => "feeding buzz",
                None => "",
            }
            .to_string(),
            or_none(s.and_then(|s| s.harmonic).map(|h| h.to_string())),
            or_none(harmonics),
            or_none(c.level_db.map(|db| format!("{db:.1}"))),
            format!("{:.1}", c.over_noise_db),
            if c.ends_in_noise { "yes" } else { "no" }.to_string(),
        ];
        out.push_str(&cells.join(","));
        out.push_str("\r\n");
    }
    out
}

/// Without a minus before a 0.
fn rate(khz_per_ms: f32) -> String {
    let text = format!("{khz_per_ms:.3}");
    match text.as_str() {
        "-0.000" => "0.000".to_string(),
        _ => text,
    }
}

/// In quotes when it needs them. A name that a spreadsheet would take for a
/// formula gets an apostrophe in front.
fn quoted(text: &str) -> String {
    let text = match text.starts_with(['=', '+', '-', '@']) {
        true => format!("'{text}"),
        false => text.to_string(),
    };
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text
    }
}

/// "recording.wav" gives "recording_calls.csv".
pub fn file_name(recording: &str) -> String {
    let stem = recording.rsplit_once('.').map_or(recording, |(s, _)| s);
    format!("{stem}_calls.csv")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::call_detect::CallKind;
    use crate::dsp::call_shape::Shape;

    #[test]
    fn each_line_has_every_column() {
        let click = CallFigures {
            kind: Some(CallKind::Single),
            start_s: 1.0,
            end_s: 1.0002,
            shape: Shape::Click,
            peak_hz: 40_000.0,
            lo_hz: 20_000.0,
            hi_hz: 90_000.0,
            loudest_at_s: 0.0,
            level_db: Some(-12.0),
            over_noise_db: 30.0,
            ends_in_noise: false,
            sweep: None,
            quiet: false,
        };
        let text = table("a.wav", &[click]);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].split(',').count(), lines[1].split(',').count());
        assert!(lines[1].starts_with("a.wav,1,1.00000,1.00020,0.200,Single call,Click,40.00,,"));
    }

    #[test]
    fn names_are_safe_in_a_spreadsheet() {
        assert_eq!(quoted("a, \"b\".wav"), "\"a, \"\"b\"\".wav\"");
        assert_eq!(quoted("=1+1.wav"), "'=1+1.wav");
        assert_eq!(file_name("night.1.wav"), "night.1_calls.csv");
    }
}
