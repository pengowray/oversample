//! The Voice tab's numbers as text.

use super::VoiceSettings;

/// "1,234": a whole number with thousands separated by commas.
pub fn grouped(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 {
        format!("\u{2212}{out}")
    } else {
        out
    }
}

/// A frequency in Hz: to the nearest 1 Hz below 1000 Hz, to the nearest
/// 10 Hz from there ("1,340 Hz").
pub fn hz_value(hz: f32) -> String {
    let rounded = if hz.abs() < 1000.0 {
        hz.round() as i64
    } else {
        (hz / 10.0).round() as i64 * 10
    };
    grouped(rounded)
}

pub fn hz(hz: f32) -> String {
    format!("{}\u{a0}Hz", hz_value(hz))
}

/// Up to `places` decimals and no trailing zeros: "5.5", "0.05", "8".
fn short(x: f32, places: usize) -> String {
    let text = format!("{x:.places$}");
    match text.contains('.') {
        true => text.trim_end_matches('0').trim_end_matches('.').to_string(),
        false => text,
    }
}

pub fn khz_text(hz: f32) -> String {
    short(hz / 1000.0, 2)
}

pub fn secs_text(secs: f32) -> String {
    short(secs, 2)
}

/// "500 to 10,000 Hz"
pub fn pitch_text(s: VoiceSettings) -> String {
    let (lo, hi) = s.pitch_hz;
    format!("{} to {}\u{a0}Hz", hz_value(lo), hz_value(hi))
}
