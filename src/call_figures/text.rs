//! How a call's figures are written, in the tab, on the spectrogram and in
//! annotations.

use crate::call_annotations::kind_label;
use crate::dsp::call_detect::CallKind;
use crate::dsp::call_shape::{CallFigures, Shape};

/// "46.9", or below 10 kHz "3.42".
pub fn khz(hz: f64) -> String {
    let khz = hz / 1000.0;
    if khz < 9.995 {
        format!("{khz:.2}")
    } else {
        format!("{khz:.1}")
    }
}

/// Milliseconds: "0.21", "5.1", "120".
pub fn ms(ms: f64) -> String {
    match ms {
        v if v < 0.995 => format!("{v:.2}"),
        v if v < 99.95 => format!("{v:.1}"),
        v => format!("{v:.0}"),
    }
}

/// With a sign: "−7.6", "+0.4".
pub fn rate(khz_per_ms: f64) -> String {
    let decimals = if khz_per_ms.abs() < 0.995 { 2 } else { 1 };
    let size = format!("{:.decimals$}", khz_per_ms.abs());
    if size.bytes().all(|b| matches!(b, b'0' | b'.')) {
        return size;
    }
    format!("{}{size}", if khz_per_ms < 0.0 { "\u{2212}" } else { "+" })
}

/// A share of the time: "41%", and "under 1%" for the clicks of a fruit bat.
pub fn share(share: f64) -> String {
    match share * 100.0 {
        percent if percent < 0.5 => "under 1%".to_string(),
        percent => format!("{percent:.0}%"),
    }
}

/// "about 41%".
pub fn about_share(of: f64) -> String {
    let text = share(of);
    match text.starts_with("under") {
        true => text,
        false => format!("about {text}"),
    }
}

/// "1st", "2nd", of harmonics.
pub fn ordinal(n: u8) -> String {
    match n {
        1 => "1st".into(),
        2 => "2nd".into(),
        3 => "3rd".into(),
        n => format!("{n}th"),
    }
}

/// "46.9 kHz, 5.1 ms"
pub fn frequency_and_length(call: &CallFigures) -> String {
    format!(
        "{}\u{a0}kHz, {}\u{a0}ms",
        khz(f64::from(call.peak_hz)),
        ms(call.length_ms())
    )
}

/// "FM-QCF, 46.9 kHz, 5.1 ms"
pub fn label(call: &CallFigures) -> String {
    format!("{}, {}", name(call), frequency_and_length(call))
}

/// The shape of a call, and for a sound that is none, what it is.
pub fn name(call: &CallFigures) -> &'static str {
    match call.kind {
        Some(
            kind
            @ (CallKind::Echo | CallKind::Tone | CallKind::PeriodicPulse | CallKind::Broadband),
        ) => kind_label(kind),
        _ => shape_name(call.shape),
    }
}

/// What the name means.
pub fn meaning(call: &CallFigures) -> &'static str {
    if call.is_echo() {
        "Probably the echo of the call before it"
    } else {
        shape_meaning(call.shape)
    }
}

/// The field's names for bat calls, and plain words for the others.
pub fn shape_name(shape: Shape) -> &'static str {
    match shape {
        Shape::Fm => "FM",
        Shape::FmQcf => "FM-QCF",
        Shape::Qcf => "QCF",
        Shape::Cf => "CF",
        Shape::CfFm => "CF-FM",
        Shape::Upsweep => "Upsweep",
        Shape::Turns => "Up and down",
        Shape::Click => "Click",
        Shape::Unclear => "Unclear shape",
    }
}

fn shape_meaning(shape: Shape) -> &'static str {
    match shape {
        Shape::Fm => "Steep sweep down",
        Shape::FmQcf => "Steep sweep down, then nearly constant",
        Shape::Qcf => "Nearly constant frequency",
        Shape::Cf => "Constant frequency",
        Shape::CfFm => "Constant frequency with a short sweep",
        Shape::Upsweep => "Sweep up",
        Shape::Turns => "The frequency goes up and down",
        Shape::Click => "All frequencies at once, very short",
        Shape::Unclear => "The frequency could not be followed",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn figures_have_three_digits_or_so() {
        assert_eq!(khz(46_940.0), "46.9");
        assert_eq!(khz(9_996.0), "10.0");
        assert_eq!(khz(3_416.0), "3.42");
        assert_eq!(ms(0.214), "0.21");
        assert_eq!(ms(0.996), "1.0");
        assert_eq!(ms(120.4), "120");
        assert_eq!(rate(-7.62), "\u{2212}7.6");
        assert_eq!(rate(0.42), "+0.42");
        assert_eq!(rate(-0.001), "0.00");
    }
}
